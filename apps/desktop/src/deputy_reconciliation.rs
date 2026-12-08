//! Host-owned integration of one isolated deputy worktree.
//!
//! The worker is allowed to prepare a commit, never to select how that commit
//! reaches the owner's checkout.  This module deliberately ignores prose and
//! artifact paths in the worker result.  Its only entrance is the typed v2
//! completion handoff, matched to a private locator and then re-derived from
//! Git while holding a repository-wide advisory lock.

use crate::deputy_completion::{OriginalWorkerStatus, WorktreeHandoff};
use eevee_runtime::deputy::{Deputy, DeputyWorkspace};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::ffi::OsStr;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

const LOCATOR_SCHEMA_VERSION: u8 = 2;
const LOCATOR_KIND: &str = "eevee_deputy_worktree_locator";
const RECEIPT_SCHEMA_VERSION: u8 = 1;
const MAX_LOCATOR_BYTES: u64 = 16 * 1024;
const MAX_LOCATOR_FILES: usize = 256;
const MAX_LOCATOR_TOTAL_BYTES: u64 = 1024 * 1024;
const MAX_GIT_CAPTURE_BYTES: usize = 1024 * 1024;
const MAX_CHANGED_PATHS: usize = 4_096;
const MAX_CHANGED_PATH_BYTES: usize = 1024 * 1024;
const MAX_COMMAND_CAPTURE_BYTES: usize = 1024 * 1024;
const MAX_EVIDENCE_STREAM_CHARS: usize = 8 * 1024;
const GIT_TIMEOUT: Duration = Duration::from_secs(30);
const MERGE_TIMEOUT: Duration = Duration::from_secs(120);
const LOCK_TIMEOUT: Duration = Duration::from_secs(15);
const OUTER_EEVEE_TIMEOUT: Duration = Duration::from_secs(3_600);
const OUTER_MERIDIAN_TIMEOUT: Duration = Duration::from_secs(1_800);
const OUTER_LOCAL_REPOSITORY_TIMEOUT: Duration = Duration::from_secs(120);
const LOCAL_REPOSITORY_POLICY_ID: &str = "local_repository_git_v1";
const LOCAL_REPOSITORY_BASE_RANGE_ARG: &str = "__EEVEE_LAUNCH_BASE__..HEAD";
static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);
#[cfg(test)]
static FAIL_TERMINAL_RECEIPT_AT_PATH: std::sync::Mutex<Option<PathBuf>> =
    std::sync::Mutex::new(None);

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
enum LocatorState {
    Prepared,
    PreservedCandidate,
    PreservedDirty,
    NotCreated,
    RetiredClean,
    Interrupted,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct WorktreeLocator {
    schema_version: u8,
    kind: String,
    task_id: String,
    attempt: u32,
    wrapper_pid: u32,
    nonce: String,
    repository: String,
    base_head: String,
    owner_ref: Option<String>,
    worktree_name: String,
    worktree_path: String,
    state: LocatorState,
    signal: Option<String>,
    worker_ref: Option<String>,
    worker_head: Option<String>,
    created_at_unix_ms: u64,
    updated_at_unix_ms: u64,
}

#[derive(Clone, Debug, Deserialize)]
struct LocatorHeader {
    schema_version: u8,
    task_id: String,
    attempt: u32,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum ReceiptState {
    Prepared,
    Integrated,
    VerificationPassed,
    VerificationFailed,
    Blocked,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct VerificationStep {
    cwd: String,
    argv: Vec<String>,
    timeout_seconds: u64,
    compare_stdout_group: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct VerificationEvidence {
    argv: Vec<String>,
    cwd: String,
    exit_code: Option<i32>,
    timed_out: bool,
    stdout: String,
    stderr: String,
    output_truncated: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct CommitMapping {
    source: String,
    integrated: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ReconciliationReceipt {
    schema_version: u8,
    task_id: String,
    attempt: u32,
    nonce: String,
    repository: String,
    owner_ref: String,
    base_head: String,
    worker_ref: String,
    worker_head: String,
    worktree_path: String,
    verification_worktree_path: String,
    #[serde(default)]
    integration_base_head: Option<String>,
    #[serde(default)]
    integration_head: Option<String>,
    #[serde(default)]
    commit_mappings: Vec<CommitMapping>,
    changed_paths: Vec<String>,
    policy_id: String,
    verification_steps: Vec<VerificationStep>,
    state: ReceiptState,
    detail: String,
    evidence: Vec<VerificationEvidence>,
    ledger_committed: bool,
    cleanup_completed: bool,
    created_at_unix_ms: u64,
    updated_at_unix_ms: u64,
}

#[derive(Clone, Debug)]
pub(crate) struct ReconciliationRequest<'a> {
    pub completion_dir: &'a Path,
    pub repository: &'a Path,
    pub deputy: &'a Deputy,
    pub task_id: &'a str,
    pub handoff: &'a WorktreeHandoff,
    pub now_unix_ms: u64,
    /// Computed by the host from the persisted `Deputy.worker`, never from the
    /// locator. A candidate is not inspected or merged while any old writer
    /// might still exist.
    pub worker_group_gone: bool,
}

/// Host-selected checkout for one backend that does not create its own
/// isolated Git workspace. The task receives only `path`; all branch,
/// locator, verification, and integration decisions remain host-owned.
#[derive(Clone, Debug)]
pub(crate) struct PreparedTaskWorktree {
    pub repository: PathBuf,
    pub path: PathBuf,
    pub branch: String,
    task_id: String,
    attempt: u32,
    nonce: String,
    base_head: String,
    owner_ref: String,
    worktree_name: String,
    created_at_unix_ms: u64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum TaskWorktreeSettlement {
    /// The task produced no repository commit and its empty checkout was
    /// safely retired.
    NoChanges,
    /// A clean advancing commit is ready for the existing host verifier.
    Candidate(WorktreeHandoff),
    /// Work exists but cannot be integrated automatically. The path stays in
    /// the durable ledger for explicit recovery.
    Preserved { path: PathBuf, reason: String },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum TerminalKind {
    Completed,
    Blocked,
    CandidateVerificationFailed,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum CurrentTargetVerification {
    Passed {
        receipt_path: PathBuf,
    },
    Failed {
        receipt_path: PathBuf,
        detail: String,
    },
}

#[derive(Clone, Debug)]
pub(crate) struct CleanupPlan {
    settlement: SettlementPlan,
    repository: PathBuf,
    worktree_path: PathBuf,
    worker_ref: String,
    worker_head: String,
}

#[derive(Clone, Debug)]
pub(crate) struct SettlementPlan {
    receipt_path: PathBuf,
    common_git_dir: PathBuf,
    repository: PathBuf,
    completion_dir: PathBuf,
    task_id: String,
    attempt: u32,
    nonce: String,
    owner_ref: String,
    integration_head: Option<String>,
    policy_id: String,
    verification_steps: Vec<VerificationStep>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct VerifiedDeploymentTarget {
    pub repository: PathBuf,
    pub head: String,
    pub policy_id: String,
    pub receipt_path: PathBuf,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum VerifiedDeploymentTargetFailure {
    /// The repository lock is temporarily occupied; preserving the completion
    /// and trying later can change the answer.
    Retryable(String),
    /// Persisted identity, receipt, repository, or owner-head evidence is
    /// inconsistent. Repeating the same check cannot make it trustworthy.
    Unavailable(String),
}

impl VerifiedDeploymentTargetFailure {
    pub(crate) fn message(&self) -> &str {
        match self {
            Self::Retryable(message) | Self::Unavailable(message) => message,
        }
    }

    #[cfg(test)]
    fn contains(&self, needle: &str) -> bool {
        self.message().contains(needle)
    }
}

impl std::fmt::Display for VerifiedDeploymentTargetFailure {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.message())
    }
}

fn verified_target_failure(error: String) -> VerifiedDeploymentTargetFailure {
    if retryable_infrastructure_error(&error) {
        VerifiedDeploymentTargetFailure::Retryable(error)
    } else {
        VerifiedDeploymentTargetFailure::Unavailable(error)
    }
}

#[derive(Clone, Debug)]
pub(crate) enum ReconciliationDisposition {
    /// Evidence is not settled yet (most commonly, the worker process group is
    /// not proven gone). Keep the completion sidecar and retry.
    Deferred(String),
    Terminal(Box<TerminalReconciliation>),
}

#[derive(Clone, Debug)]
pub(crate) struct TerminalReconciliation {
    pub kind: TerminalKind,
    pub code: String,
    pub message: String,
    pub receipt_path: Option<PathBuf>,
    pub settlement: Option<SettlementPlan>,
    pub cleanup: Option<CleanupPlan>,
    pub ledger_already_committed: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum ReconciliationFailure {
    Retryable(String),
    SecurityBlocked(String),
}

#[derive(Clone, Debug)]
struct VerificationPolicy {
    id: String,
    steps: Vec<VerificationStep>,
    outer_timeout: Duration,
}

#[derive(Clone, Debug)]
struct GitWorktree {
    path: PathBuf,
    head: String,
    branch: Option<String>,
    locked: bool,
    prunable: bool,
}

#[derive(Debug)]
struct CommandCapture {
    status: ExitStatus,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
    stdout_truncated: bool,
    stderr_truncated: bool,
    timed_out: bool,
}

#[derive(Debug)]
struct AdvisoryLock {
    file: File,
}

impl Drop for AdvisoryLock {
    fn drop(&mut self) {
        #[cfg(unix)]
        unsafe {
            libc::flock(std::os::fd::AsRawFd::as_raw_fd(&self.file), libc::LOCK_UN);
        }
    }
}

/// Create one registered worktree before a host-managed backend can write.
///
/// Creation is serialized with reconciliation so a new task cannot snapshot a
/// half-integrated owner branch. The checkout starts at the exact owner HEAD,
/// has a unique branch, and lives at the path the existing typed reconciler
/// already validates.
pub(crate) fn prepare_task_worktree(
    completion_dir: &Path,
    repository: &Path,
    task_id: &str,
    now_unix_ms: u64,
) -> Result<PreparedTaskWorktree, String> {
    if task_id.is_empty()
        || task_id.len() > 240
        || !task_id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
    {
        return Err("task id is unsafe for worktree isolation".into());
    }
    if now_unix_ms == 0 {
        return Err("worktree preparation requires a real timestamp".into());
    }
    let repository = canonical_directory(repository, "task repository")?;
    let common_git_dir = git_common_directory(&repository)?;
    let _lock = acquire_repository_lock(&common_git_dir)?;
    let owner = current_owner_state(&repository)?;
    let owner_ref = owner.reference.ok_or_else(|| {
        "owner checkout is detached; isolated integration is unavailable".to_string()
    })?;
    validate_branch_ref(&owner_ref)?;
    validate_object_id(&owner.head)?;

    let nonce = task_worktree_nonce(task_id, now_unix_ms);
    let task_digest = locator_filename_prefix(task_id)
        .trim_start_matches("worktree-locator-")
        .trim_end_matches('-')
        .to_string();
    let worktree_name = format!("eevee-codex-{task_digest}-{}-a1", &nonce[..8]);
    // The worker needs to write its own branch ref while remaining unable to
    // mutate any owner branch. A unique ref namespace gives the Codex sandbox
    // one task-scoped directory it can safely admit for `<ref>.lock` updates.
    let branch_scope = format!("{task_digest}-{}-a1", &nonce[..8]);
    let branch = format!("eevee/tasks/{branch_scope}/worker");
    let parent = repository.join(".claude").join("worktrees");
    ensure_real_directory(&repository.join(".claude"), "task worktree root")?;
    ensure_real_directory(&parent, "task worktree directory")?;
    require_no_symlink_components(&repository, &parent)?;
    ensure_worktree_path_is_ignored(&repository, &common_git_dir)?;
    let path = parent.join(&worktree_name);
    if path.exists() {
        return Err("task worktree path already exists".into());
    }
    let branch_ref = format!("refs/heads/{branch}");
    let existing = git_capture(
        &repository,
        &["show-ref", "--verify", "--quiet", &branch_ref],
        GIT_TIMEOUT,
        16 * 1024,
    )?;
    if existing.status.success() {
        return Err("task worktree branch already exists".into());
    }
    if existing.status.code() != Some(1) {
        return Err("Git could not prove the task branch absent".into());
    }
    let added = git_capture(
        &repository,
        &[
            "worktree",
            "add",
            "-b",
            &branch,
            path.to_str()
                .ok_or_else(|| "task worktree path is not UTF-8".to_string())?,
            &owner.head,
        ],
        GIT_TIMEOUT,
        MAX_GIT_CAPTURE_BYTES,
    )?;
    require_success(&added, "task worktree creation")?;
    let path = canonical_directory(&path, "task worktree")?;
    require_no_symlink_components(&repository, &path)?;

    // The completion directory is part of the durable identity even though
    // its locator is published only after the backend exits and the exact
    // worker PID is known.
    require_private_directory(completion_dir, "completion directory")?;
    Ok(PreparedTaskWorktree {
        repository,
        path,
        branch,
        task_id: task_id.to_string(),
        attempt: 1,
        nonce,
        base_head: owner.head,
        owner_ref,
        worktree_name,
        created_at_unix_ms: now_unix_ms,
    })
}

/// Settle the isolated checkout after the backend process has exited.
pub(crate) fn settle_task_worktree(
    completion_dir: &Path,
    prepared: &PreparedTaskWorktree,
    worker_pid: u32,
    successful: bool,
    engine_exit_code: Option<i32>,
    now_unix_ms: u64,
) -> Result<TaskWorktreeSettlement, String> {
    if worker_pid == 0 {
        return Ok(TaskWorktreeSettlement::Preserved {
            path: prepared.path.clone(),
            reason:
                "the backend PID was not durably recorded, so isolated work cannot be authenticated"
                    .into(),
        });
    }
    let common_git_dir = git_common_directory(&prepared.repository)?;
    let _lock = acquire_repository_lock(&common_git_dir)?;
    let actual = canonical_directory(&prepared.path, "task worktree")?;
    if actual != prepared.path {
        return Err("task worktree moved before settlement".into());
    }

    // Generated ignored files cannot be part of a Git candidate. Removing only
    // ignored files inside this dedicated checkout is deterministic and cannot
    // touch owner or tracked work.
    let cleaned = git_capture(
        &prepared.path,
        &["clean", "-f", "-d", "-X", "--"],
        GIT_TIMEOUT,
        MAX_GIT_CAPTURE_BYTES,
    )?;
    require_success(&cleaned, "task ignored-file cleanup")?;
    let status = git_capture(
        &prepared.path,
        &["status", "--porcelain=v2", "-z", "--untracked-files=all"],
        GIT_TIMEOUT,
        MAX_GIT_CAPTURE_BYTES,
    )?;
    require_success(&status, "task worktree status")?;
    let worker_ref = git_text_value(&prepared.path, &["symbolic-ref", "HEAD"]).ok();
    let worker_head = git_text_value(&prepared.path, &["rev-parse", "--verify", "HEAD"]).ok();

    if status.stdout_truncated || !status.stdout.is_empty() {
        publish_task_locator(
            completion_dir,
            prepared,
            worker_pid,
            LocatorState::PreservedDirty,
            worker_ref,
            worker_head,
            now_unix_ms,
        )?;
        return Ok(TaskWorktreeSettlement::Preserved {
            path: prepared.path.clone(),
            reason: "the isolated checkout contains uncommitted or untracked changes".into(),
        });
    }

    let worker_ref = worker_ref.ok_or_else(|| "task worktree is detached".to_string())?;
    let worker_head = worker_head.ok_or_else(|| "task worktree HEAD is unreadable".to_string())?;
    validate_branch_ref(&worker_ref)?;
    validate_object_id(&worker_head)?;
    let expected_ref = format!("refs/heads/{}", prepared.branch);
    if worker_ref != expected_ref {
        return Err("task changed its host-owned branch identity".into());
    }
    if worker_head == prepared.base_head {
        retire_empty_task_worktree(prepared)?;
        return Ok(TaskWorktreeSettlement::NoChanges);
    }
    let ancestor = git_capture(
        &prepared.repository,
        &[
            "merge-base",
            "--is-ancestor",
            &prepared.base_head,
            &worker_head,
        ],
        GIT_TIMEOUT,
        16 * 1024,
    )?;
    if !ancestor.status.success() {
        publish_task_locator(
            completion_dir,
            prepared,
            worker_pid,
            LocatorState::PreservedDirty,
            Some(worker_ref),
            Some(worker_head),
            now_unix_ms,
        )?;
        return Ok(TaskWorktreeSettlement::Preserved {
            path: prepared.path.clone(),
            reason: "the isolated branch no longer descends from its exact launch base".into(),
        });
    }
    if !successful || engine_exit_code != Some(0) {
        publish_task_locator(
            completion_dir,
            prepared,
            worker_pid,
            LocatorState::PreservedDirty,
            Some(worker_ref),
            Some(worker_head),
            now_unix_ms,
        )?;
        return Ok(TaskWorktreeSettlement::Preserved {
            path: prepared.path.clone(),
            reason: "the backend did not finish successfully, so its commit was preserved without integration"
                .into(),
        });
    }
    publish_task_locator(
        completion_dir,
        prepared,
        worker_pid,
        LocatorState::PreservedCandidate,
        Some(worker_ref),
        Some(worker_head),
        now_unix_ms,
    )?;
    Ok(TaskWorktreeSettlement::Candidate(WorktreeHandoff {
        attempt: prepared.attempt,
        nonce: prepared.nonce.clone(),
        original_status: OriginalWorkerStatus::Completed,
        engine_exit_code: 0,
    }))
}

/// Retire a checkout that was prepared but never handed to a backend. This is
/// intentionally stricter than forced cleanup: if anything changed after
/// preparation, the path is preserved and the caller receives an error.
pub(crate) fn abort_prepared_task_worktree(prepared: &PreparedTaskWorktree) -> Result<(), String> {
    let common_git_dir = git_common_directory(&prepared.repository)?;
    let _lock = acquire_repository_lock(&common_git_dir)?;
    let status = git_capture(
        &prepared.path,
        &["status", "--porcelain=v2", "-z", "--untracked-files=all"],
        GIT_TIMEOUT,
        MAX_GIT_CAPTURE_BYTES,
    )?;
    require_success(&status, "unstarted task worktree status")?;
    if status.stdout_truncated || !status.stdout.is_empty() {
        return Err("unstarted task worktree unexpectedly contains changes".into());
    }
    let worker_ref = git_text_value(&prepared.path, &["symbolic-ref", "HEAD"])?;
    let worker_head = git_text_value(&prepared.path, &["rev-parse", "--verify", "HEAD"])?;
    if worker_ref != format!("refs/heads/{}", prepared.branch) || worker_head != prepared.base_head
    {
        return Err("unstarted task worktree identity changed before cleanup".into());
    }
    retire_empty_task_worktree(prepared)
}

fn task_worktree_nonce(task_id: &str, now_unix_ms: u64) -> String {
    use sha2::{Digest, Sha256};
    let sequence = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let digest = format!(
        "{:x}",
        Sha256::digest(
            format!(
                "{task_id}\0{now_unix_ms}\0{}\0{sequence}",
                std::process::id()
            )
            .as_bytes()
        )
    );
    digest[..32].to_string()
}

fn ensure_real_directory(path: &Path, label: &str) -> Result<(), String> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_dir() && !metadata.file_type().is_symlink() => {
            Ok(())
        }
        Ok(_) => Err(format!("{label} is not a real directory")),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            fs::create_dir(path).map_err(|error| format!("could not create {label}: {error}"))
        }
        Err(error) => Err(format!("could not inspect {label}: {error}")),
    }
}

fn ensure_worktree_path_is_ignored(repository: &Path, common_git_dir: &Path) -> Result<(), String> {
    let ignored = git_capture(
        repository,
        &["check-ignore", "-q", "--", ".claude/worktrees"],
        GIT_TIMEOUT,
        16 * 1024,
    )?;
    if ignored.status.success() {
        return Ok(());
    }
    if ignored.status.code() != Some(1) {
        return Err("Git could not determine whether the worktree root is ignored".into());
    }
    let info = common_git_dir.join("info");
    ensure_real_directory(&info, "Git info directory")?;
    let exclude = info.join("exclude");
    let existing = match fs::read_to_string(&exclude) {
        Ok(value) => value,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(format!("could not read Git exclude file: {error}")),
    };
    if !existing
        .lines()
        .any(|line| line.trim() == ".claude/worktrees/")
    {
        let mut options = OpenOptions::new();
        options.create(true).append(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options
                .mode(0o600)
                .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC);
        }
        let mut file = options
            .open(&exclude)
            .map_err(|error| format!("could not open Git exclude file: {error}"))?;
        if !existing.is_empty() && !existing.ends_with('\n') {
            file.write_all(b"\n")
                .map_err(|error| format!("could not extend Git exclude file: {error}"))?;
        }
        file.write_all(b".claude/worktrees/\n")
            .and_then(|_| file.sync_all())
            .map_err(|error| format!("could not persist Git worktree exclusion: {error}"))?;
    }
    let verified = git_capture(
        repository,
        &["check-ignore", "-q", "--", ".claude/worktrees"],
        GIT_TIMEOUT,
        16 * 1024,
    )?;
    if !verified.status.success() {
        return Err("the task worktree root is visible in the owner's Git status".into());
    }
    Ok(())
}

fn git_text_value(repository: &Path, arguments: &[&str]) -> Result<String, String> {
    let output = git_capture(repository, arguments, GIT_TIMEOUT, MAX_GIT_CAPTURE_BYTES)?;
    require_success(&output, "Git identity read")?;
    parse_single_line(&output.stdout, "Git identity").map(str::to_string)
}

fn publish_task_locator(
    completion_dir: &Path,
    prepared: &PreparedTaskWorktree,
    worker_pid: u32,
    state: LocatorState,
    worker_ref: Option<String>,
    worker_head: Option<String>,
    now_unix_ms: u64,
) -> Result<(), String> {
    let locator = WorktreeLocator {
        schema_version: LOCATOR_SCHEMA_VERSION,
        kind: LOCATOR_KIND.into(),
        task_id: prepared.task_id.clone(),
        attempt: prepared.attempt,
        wrapper_pid: worker_pid,
        nonce: prepared.nonce.clone(),
        repository: path_string(&prepared.repository)?,
        base_head: prepared.base_head.clone(),
        owner_ref: Some(prepared.owner_ref.clone()),
        worktree_name: prepared.worktree_name.clone(),
        worktree_path: path_string(&prepared.path)?,
        state,
        signal: None,
        worker_ref,
        worker_head,
        created_at_unix_ms: prepared.created_at_unix_ms,
        updated_at_unix_ms: now_unix_ms.max(prepared.created_at_unix_ms),
    };
    let directory = completion_dir.join("worktree-locators");
    prepare_private_directory(&directory)?;
    let destination = directory.join(format!(
        "{}a{}-p{}-{}.json",
        locator_filename_prefix(&prepared.task_id),
        prepared.attempt,
        worker_pid,
        prepared.nonce
    ));
    if destination.exists() {
        return Err("task worktree locator already exists".into());
    }
    let payload = serde_json::to_vec_pretty(&locator)
        .map_err(|error| format!("could not encode task worktree locator: {error}"))?;
    if payload.len() as u64 > MAX_LOCATOR_BYTES {
        return Err("task worktree locator exceeds its byte bound".into());
    }
    let sequence = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let temporary = directory.join(format!(
        ".task-locator-{}-{sequence}.tmp",
        std::process::id()
    ));
    let result = (|| -> Result<(), String> {
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options
                .mode(0o600)
                .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC);
        }
        let mut file = options
            .open(&temporary)
            .map_err(|error| format!("could not create task worktree locator: {error}"))?;
        file.write_all(&payload)
            .and_then(|_| file.write_all(b"\n"))
            .and_then(|_| file.sync_all())
            .map_err(|error| format!("could not sync task worktree locator: {error}"))?;
        fs::rename(&temporary, &destination)
            .map_err(|error| format!("could not publish task worktree locator: {error}"))?;
        File::open(&directory)
            .and_then(|directory| directory.sync_all())
            .map_err(|error| format!("could not sync task locator directory: {error}"))
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

fn retire_empty_task_worktree(prepared: &PreparedTaskWorktree) -> Result<(), String> {
    let removed = git_capture(
        &prepared.repository,
        &[
            "worktree",
            "remove",
            prepared
                .path
                .to_str()
                .ok_or_else(|| "task worktree path is not UTF-8".to_string())?,
        ],
        GIT_TIMEOUT,
        MAX_GIT_CAPTURE_BYTES,
    )?;
    require_success(&removed, "empty task worktree removal")?;
    let branch_ref = format!("refs/heads/{}", prepared.branch);
    let deleted = git_capture(
        &prepared.repository,
        &["update-ref", "-d", &branch_ref, &prepared.base_head],
        GIT_TIMEOUT,
        16 * 1024,
    )?;
    require_success(&deleted, "empty task branch retirement")
}

/// Reconcile one typed v2 handoff. All expensive work runs synchronously; the
/// caller is responsible for invoking this through a blocking-worker pool.
pub(crate) fn reconcile(
    request: &ReconciliationRequest<'_>,
) -> Result<ReconciliationDisposition, ReconciliationFailure> {
    classify_reconciliation_result(reconcile_with_policy(request, None))
}

fn classify_reconciliation_result(
    result: Result<ReconciliationDisposition, String>,
) -> Result<ReconciliationDisposition, ReconciliationFailure> {
    result.map_err(|error| {
        if let Some(error) = error.strip_prefix("post_integration_retryable: ") {
            ReconciliationFailure::Retryable(error.to_string())
        } else if retryable_infrastructure_error(&error) {
            ReconciliationFailure::Retryable(error)
        } else {
            ReconciliationFailure::SecurityBlocked(error)
        }
    })
}

pub(crate) fn repository_serialization_key(repository: &Path) -> Result<PathBuf, String> {
    let repository = canonical_directory(repository, "reconciliation repository")?;
    git_common_directory(&repository)
}

pub(crate) fn retryable_infrastructure_error(error: &str) -> bool {
    error.starts_with("could not ")
        || error.contains(" timed out")
        || error.contains("disappeared before")
        || error.contains("unfinished temporary file")
        || error.contains("lock is unavailable")
        || error.contains("scan encountered")
}

fn reconcile_with_policy(
    request: &ReconciliationRequest<'_>,
    policy_override: Option<VerificationPolicy>,
) -> Result<ReconciliationDisposition, String> {
    validate_typed_handoff(request.handoff)?;
    let canonical_repository = canonical_directory(request.repository, "selected repository")?;
    let common_git_dir = git_common_directory(&canonical_repository)?;
    let _lock = acquire_repository_lock(&common_git_dir)?;
    let receipt_path = receipt_path(
        &common_git_dir,
        request.task_id,
        request.handoff.attempt,
        &request.handoff.nonce,
    )?;
    let existing_receipt = if receipt_path.exists() {
        let receipt = load_receipt(&receipt_path)?;
        validate_receipt_static_identity(&receipt, request, &canonical_repository)?;
        if receipt_state_is_terminal(&receipt.state) {
            if !request.worker_group_gone {
                return Ok(ReconciliationDisposition::Deferred(
                    "persisted deputy worker process group is not proven gone".into(),
                ));
            }
            // A terminal receipt is durable host-authored evidence. Replaying
            // it must not depend on today's policy binaries or on a candidate
            // checkout that verified cleanup may already have removed.
            return terminal_from_recorded_receipt(
                &receipt,
                &receipt_path,
                &common_git_dir,
                request.completion_dir,
            );
        }
        Some(receipt)
    } else {
        None
    };
    if !request.worker_group_gone {
        return Ok(ReconciliationDisposition::Deferred(
            "persisted deputy worker process group is not proven gone".into(),
        ));
    }
    let policy = match policy_override {
        Some(policy) => policy,
        None => verification_policy(&request.deputy.workspace, &canonical_repository)?,
    };
    if let Some(receipt) = existing_receipt.as_ref() {
        validate_receipt_base_identity(receipt, request, &canonical_repository, &policy)?;
    }
    let recovery_owner = existing_receipt
        .as_ref()
        .map(|_| current_owner_state(&canonical_repository))
        .transpose()?;
    let resume_post_integration = existing_receipt.as_ref().is_some_and(|receipt| {
        receipt.state == ReceiptState::Integrated
            || (receipt.state == ReceiptState::Prepared
                && recovery_owner.as_ref().is_some_and(|owner| {
                    owner.reference.as_deref() == Some(receipt.owner_ref.as_str())
                        && owner.head == receipt.worker_head
                }))
    });
    let (derived, mut receipt) = if resume_post_integration {
        let mut receipt = existing_receipt
            .ok_or_else(|| "post-integration recovery omitted its loaded receipt".to_string())?;
        if receipt.state == ReceiptState::Integrated && receipt.integration_head.is_none() {
            let owner = recovery_owner
                .as_ref()
                .ok_or_else(|| "integrated receipt recovery omitted owner state".to_string())?;
            if owner.reference.as_deref() != Some(receipt.owner_ref.as_str())
                || owner.head != receipt.worker_head
            {
                return Err(
                    "legacy integrated receipt is not at its exact recorded worker head".into(),
                );
            }
            let commits = linear_commit_range(
                &canonical_repository,
                &receipt.base_head,
                &receipt.worker_head,
            )?;
            receipt.integration_base_head = Some(receipt.base_head.clone());
            receipt.integration_head = Some(receipt.worker_head.clone());
            receipt.commit_mappings = commits
                .into_iter()
                .map(|source| CommitMapping {
                    integrated: source.clone(),
                    source,
                })
                .collect();
            receipt.state = ReceiptState::Prepared;
            receipt.detail =
                "recovered legacy post-merge checkpoint; exact verification remains pending".into();
            receipt.updated_at_unix_ms = request.now_unix_ms;
            write_receipt_atomic(&receipt_path, &receipt, false)
                .map_err(post_integration_retryable)?;
        }
        if receipt.state == ReceiptState::Prepared {
            if receipt.integration_head.is_none() {
                let commits = linear_commit_range(
                    &canonical_repository,
                    &receipt.base_head,
                    &receipt.worker_head,
                )?;
                receipt.integration_base_head = Some(receipt.base_head.clone());
                receipt.integration_head = Some(receipt.worker_head.clone());
                receipt.commit_mappings = commits
                    .into_iter()
                    .map(|source| CommitMapping {
                        integrated: source.clone(),
                        source,
                    })
                    .collect();
            }
            receipt.detail =
                "recovered exact worker target after merge completed before receipt update; exact verification remains pending"
                    .into();
            receipt.updated_at_unix_ms = request.now_unix_ms;
            write_receipt_atomic(&receipt_path, &receipt, false)
                .map_err(post_integration_retryable)?;
        }
        let derived = DerivedCandidate {
            base_head: receipt.base_head.clone(),
            owner_ref: receipt.owner_ref.clone(),
            worker_head: receipt.worker_head.clone(),
            worker_ref: receipt.worker_ref.clone(),
            worktree_path: PathBuf::from(&receipt.worktree_path),
        };
        (derived, receipt)
    } else {
        let locator = select_locator(request, &canonical_repository)?;
        // Locator strings identify what to look for; Git is the authority for
        // the actual checkout/ref/head tuple.
        let worktrees = list_worktrees(&canonical_repository)?;
        let derived = validate_and_derive_candidate(
            request,
            &canonical_repository,
            &locator,
            &worktrees,
            existing_receipt.is_some(),
        )?;
        if let Some(receipt) = existing_receipt {
            validate_receipt_identity(&receipt, request, &canonical_repository, &derived, &policy)?;
            (derived, receipt)
        } else {
            let changed_paths = changed_paths(
                &canonical_repository,
                &derived.base_head,
                &derived.worker_head,
            )?;
            validate_candidate_path_types(
                &canonical_repository,
                &derived.base_head,
                &derived.worker_head,
                &changed_paths,
            )?;
            prove_no_owner_overlap(&canonical_repository, &changed_paths)?;
            let receipt = ReconciliationReceipt {
                schema_version: RECEIPT_SCHEMA_VERSION,
                task_id: request.task_id.to_string(),
                attempt: request.handoff.attempt,
                nonce: request.handoff.nonce.clone(),
                repository: path_string(&canonical_repository)?,
                owner_ref: derived.owner_ref.clone(),
                base_head: derived.base_head.clone(),
                worker_ref: derived.worker_ref.clone(),
                worker_head: derived.worker_head.clone(),
                worktree_path: path_string(&derived.worktree_path)?,
                verification_worktree_path: path_string(&verification_checkout_path(
                    &common_git_dir,
                    request.task_id,
                    request.handoff.attempt,
                    &request.handoff.nonce,
                ))?,
                integration_base_head: None,
                integration_head: None,
                commit_mappings: Vec::new(),
                changed_paths,
                policy_id: policy.id.clone(),
                verification_steps: policy.steps.clone(),
                state: ReceiptState::Prepared,
                detail: "candidate validation passed; no Git mutation has occurred".into(),
                evidence: Vec::new(),
                ledger_committed: false,
                cleanup_completed: false,
                created_at_unix_ms: request.now_unix_ms,
                updated_at_unix_ms: request.now_unix_ms,
            };
            write_receipt_atomic(&receipt_path, &receipt, true)?;
            (derived, receipt)
        }
    };

    match receipt.state {
        ReceiptState::Blocked => {
            return Ok(terminal_from_receipt(
                TerminalKind::Blocked,
                "worktree_reconciliation_blocked",
                &receipt,
                &receipt_path,
                &common_git_dir,
                &derived,
                request.completion_dir,
            ));
        }
        ReceiptState::VerificationFailed => {
            return Ok(terminal_from_receipt(
                TerminalKind::CandidateVerificationFailed,
                "candidate_verification_failed",
                &receipt,
                &receipt_path,
                &common_git_dir,
                &derived,
                request.completion_dir,
            ));
        }
        ReceiptState::VerificationPassed => {
            return Ok(terminal_from_receipt(
                TerminalKind::Completed,
                "worktree_reconciliation_verified",
                &receipt,
                &receipt_path,
                &common_git_dir,
                &derived,
                request.completion_dir,
            ));
        }
        ReceiptState::Prepared | ReceiptState::Integrated => {}
    }

    if receipt.state == ReceiptState::Prepared {
        if receipt.integration_head.is_none() {
            // A fresh handoff still has its source checkout, so re-prove its
            // immutable candidate state immediately before deriving a target.
            // Crash recovery may legitimately continue from the host receipt
            // after that source checkout has been manually retired.
            if derived.worktree_path.exists() {
                validate_worker_repository_state(&canonical_repository, &derived)?;
            }
            prepare_integration_target(
                &canonical_repository,
                &receipt_path,
                &mut receipt,
                request.now_unix_ms,
            )?;
        }
        let mut verification =
            run_exact_verification(&canonical_repository, &common_git_dir, &receipt, &policy)
                .map_err(post_integration_retryable)?;
        let owner_after = current_owner_state(&canonical_repository)?;
        let expected_base = receipt
            .integration_base_head
            .as_deref()
            .ok_or_else(|| "verified receipt omitted its integration base".to_string())?;
        if owner_after.reference.as_deref() != Some(receipt.owner_ref.as_str())
            || (owner_after.head != expected_base
                && receipt.integration_head.as_deref() != Some(owner_after.head.as_str()))
        {
            verification.passed = false;
            verification.evidence.push(host_verification_evidence(
                &canonical_repository,
                format!(
                    "owner ref or HEAD drifted during exact-tree verification; expected {} at {} and found {:?} at {}",
                    receipt.owner_ref, expected_base, owner_after.reference, owner_after.head
                ),
            ));
        }
        receipt.evidence = verification.evidence;
        receipt.updated_at_unix_ms = request.now_unix_ms;
        if !verification.passed {
            receipt.state = ReceiptState::VerificationFailed;
            receipt.detail = format!(
                "{} rejected the isolated target before owner integration; candidate and evidence were retained",
                receipt.policy_id
            );
            write_receipt_atomic(&receipt_path, &receipt, false)?;
            return Ok(terminal_from_receipt(
                TerminalKind::CandidateVerificationFailed,
                "candidate_verification_failed",
                &receipt,
                &receipt_path,
                &common_git_dir,
                &derived,
                request.completion_dir,
            ));
        }
        receipt.state = ReceiptState::Integrated;
        receipt.detail = format!(
            "{} verified exact derived target {}; owner fast-forward is pending",
            receipt.policy_id,
            receipt.integration_head.as_deref().unwrap_or("missing")
        );
        write_receipt_atomic(&receipt_path, &receipt, false)?;
    }

    // `Integrated` is a durable pre-merge verification checkpoint. The only
    // mutation of the owner's checkout is this exact hooks-disabled ff-only
    // merge to the host-derived and already-verified target.
    let integration_base = receipt
        .integration_base_head
        .as_deref()
        .ok_or_else(|| "verified receipt omitted its integration base".to_string())?;
    let integration_head = receipt
        .integration_head
        .as_deref()
        .ok_or_else(|| "verified receipt omitted its integration head".to_string())?;
    let owner = current_owner_state(&canonical_repository).map_err(post_integration_retryable)?;
    if owner.reference.as_deref() != Some(receipt.owner_ref.as_str()) {
        return Err("owner symbolic ref changed after isolated verification".into());
    }
    if owner.head == integration_base {
        prove_no_owner_overlap(&canonical_repository, &receipt.changed_paths)?;
        let merge = git_capture(
            &canonical_repository,
            &[
                "-c",
                "core.hooksPath=/dev/null",
                "merge",
                "--ff-only",
                "--no-edit",
                integration_head,
            ],
            MERGE_TIMEOUT,
            MAX_GIT_CAPTURE_BYTES,
        )
        .map_err(post_integration_retryable)?;
        require_success(&merge, "verified fast-forward integration")
            .map_err(post_integration_retryable)?;
    } else if owner.head != integration_head {
        return Err(format!(
            "owner HEAD changed after verification; expected base {integration_base} or integrated target {integration_head}, found {}",
            owner.head
        ));
    }
    let after = current_owner_state(&canonical_repository).map_err(post_integration_retryable)?;
    if after.reference.as_deref() != Some(receipt.owner_ref.as_str())
        || after.head != integration_head
    {
        return Err(post_integration_retryable(
            "verified fast-forward returned without placing the owner at the exact integration head"
                .into(),
        ));
    }
    receipt.state = ReceiptState::VerificationPassed;
    receipt.detail = format!(
        "{} passed on exact target {}; owner ref fast-forwarded from {}",
        receipt.policy_id, integration_head, integration_base
    );
    receipt.updated_at_unix_ms = request.now_unix_ms;
    write_receipt_atomic(&receipt_path, &receipt, false).map_err(post_integration_retryable)?;
    Ok(terminal_from_receipt(
        TerminalKind::Completed,
        "worktree_reconciliation_verified",
        &receipt,
        &receipt_path,
        &common_git_dir,
        &derived,
        request.completion_dir,
    ))
}

fn post_integration_retryable(error: String) -> String {
    format!("post_integration_retryable: {error}")
}

/// Independently verify the owner's exact current commit when a bounded
/// capability worker correctly concludes that no further repository change is
/// needed. A worker's green-test claim is not completion evidence; this runs
/// the same host-selected policy in the same detached private checkout used
/// for candidates and writes a durable receipt either way.
pub(crate) fn verify_current_repository_target(
    repository: &Path,
    deputy: &Deputy,
    task_id: &str,
    now_unix_ms: u64,
) -> Result<CurrentTargetVerification, String> {
    let canonical_repository = canonical_directory(repository, "selected repository")?;
    let common_git_dir = git_common_directory(&canonical_repository)?;
    let _lock = acquire_repository_lock(&common_git_dir)?;
    let policy = verification_policy(&deputy.workspace, &canonical_repository)?;
    let owner = current_owner_state(&canonical_repository)?;
    let owner_ref = owner.reference.ok_or_else(|| {
        "current-target verification requires the owner checkout on a symbolic branch".to_string()
    })?;
    let attempt = 1;
    let nonce = {
        use sha2::{Digest, Sha256};
        let digest = format!(
            "{:x}",
            Sha256::digest(format!("{task_id}\0current-target-verification").as_bytes())
        );
        digest[..32].to_string()
    };
    let receipt_path = receipt_path(&common_git_dir, task_id, attempt, &nonce)?;
    let existing_receipt = if receipt_path.exists() {
        let receipt = load_receipt(&receipt_path)?;
        if receipt.task_id != task_id
            || receipt.attempt != attempt
            || receipt.nonce != nonce
            || Path::new(&receipt.repository) != canonical_repository
            || receipt.owner_ref != owner_ref
            || receipt.integration_head.as_deref() != Some(owner.head.as_str())
        {
            return Err(
                "current-target verification receipt does not match the exact owner target".into(),
            );
        }
        match receipt.state {
            ReceiptState::VerificationPassed => {
                return Ok(CurrentTargetVerification::Passed { receipt_path });
            }
            ReceiptState::VerificationFailed | ReceiptState::Blocked => {
                return Ok(CurrentTargetVerification::Failed {
                    receipt_path,
                    detail: receipt.detail,
                });
            }
            ReceiptState::Prepared | ReceiptState::Integrated => Some(receipt),
        }
    } else {
        None
    };
    let fresh_receipt = existing_receipt.is_none();
    let repository_path = path_string(&canonical_repository)?;
    let verification_worktree_path = path_string(&verification_checkout_path(
        &common_git_dir,
        task_id,
        attempt,
        &nonce,
    ))?;
    let mut receipt = existing_receipt.unwrap_or_else(|| ReconciliationReceipt {
        schema_version: RECEIPT_SCHEMA_VERSION,
        task_id: task_id.to_string(),
        attempt,
        nonce: nonce.clone(),
        repository: repository_path.clone(),
        owner_ref: owner_ref.clone(),
        base_head: owner.head.clone(),
        worker_ref: "host-current-target".into(),
        worker_head: owner.head.clone(),
        worktree_path: repository_path,
        verification_worktree_path,
        integration_base_head: Some(owner.head.clone()),
        integration_head: Some(owner.head.clone()),
        commit_mappings: Vec::new(),
        changed_paths: Vec::new(),
        policy_id: policy.id.clone(),
        verification_steps: policy.steps.clone(),
        state: ReceiptState::Prepared,
        detail: "host verification of an unchanged exact owner target is pending".into(),
        evidence: Vec::new(),
        ledger_committed: false,
        cleanup_completed: false,
        created_at_unix_ms: now_unix_ms,
        updated_at_unix_ms: now_unix_ms,
    });
    if fresh_receipt {
        write_receipt_atomic(&receipt_path, &receipt, true)?;
    }
    let mut verification =
        run_exact_verification(&canonical_repository, &common_git_dir, &receipt, &policy)
            .map_err(post_integration_retryable)?;
    let owner_after = current_owner_state(&canonical_repository)?;
    if owner_after.reference.as_deref() != Some(receipt.owner_ref.as_str())
        || owner_after.head != owner.head
    {
        verification.passed = false;
        verification.evidence.push(host_verification_evidence(
            &canonical_repository,
            format!(
                "owner ref or HEAD drifted during current-target verification; expected {} at {} and found {:?} at {}",
                receipt.owner_ref, owner.head, owner_after.reference, owner_after.head
            ),
        ));
    }
    receipt.evidence = verification.evidence;
    receipt.updated_at_unix_ms = now_unix_ms;
    // The caller persists the deputy and capability ledger after this
    // receipt returns. Do not pre-claim that separate transaction here.
    receipt.ledger_committed = false;
    receipt.cleanup_completed = true;
    if verification.passed {
        receipt.state = ReceiptState::VerificationPassed;
        receipt.detail = format!(
            "{} passed on unchanged exact owner target {}",
            receipt.policy_id, owner.head
        );
        write_receipt_atomic(&receipt_path, &receipt, false)?;
        Ok(CurrentTargetVerification::Passed { receipt_path })
    } else {
        receipt.state = ReceiptState::VerificationFailed;
        receipt.detail = format!(
            "{} rejected unchanged exact owner target {}",
            receipt.policy_id, owner.head
        );
        let detail = receipt.detail.clone();
        write_receipt_atomic(&receipt_path, &receipt, false)?;
        Ok(CurrentTargetVerification::Failed {
            receipt_path,
            detail,
        })
    }
}

fn prepare_integration_target(
    repository: &Path,
    receipt_path: &Path,
    receipt: &mut ReconciliationReceipt,
    now_unix_ms: u64,
) -> Result<(), String> {
    if receipt.integration_base_head.is_some() || receipt.integration_head.is_some() {
        if receipt.integration_base_head.is_some()
            && receipt.integration_head.is_some()
            && !receipt.commit_mappings.is_empty()
        {
            return Ok(());
        }
        return Err("prepared receipt contains an incomplete integration target".into());
    }
    let owner = current_owner_state(repository)?;
    if owner.reference.as_deref() != Some(receipt.owner_ref.as_str()) {
        return Err("owner symbolic ref changed before integration target preparation".into());
    }
    let ancestor = git_capture(
        repository,
        &[
            "merge-base",
            "--is-ancestor",
            &receipt.base_head,
            &owner.head,
        ],
        GIT_TIMEOUT,
        64 * 1024,
    )?;
    if !ancestor.status.success() {
        return Err("current owner HEAD no longer descends from the candidate launch base".into());
    }
    prove_no_owner_overlap(repository, &receipt.changed_paths)?;
    if owner.head != receipt.base_head {
        let owner_paths = changed_paths_allow_empty(repository, &receipt.base_head, &owner.head)?;
        let ignorecase = git_boolean_config(repository, "core.ignorecase")?;
        if let Some((candidate, owner_path)) =
            first_overlap(&receipt.changed_paths, &owner_paths, ignorecase)
        {
            return Err(format!(
                "parallel candidate path `{candidate}` overlaps owner-advanced path `{owner_path}`"
            ));
        }
    }
    let source_commits = linear_commit_range(repository, &receipt.base_head, &receipt.worker_head)?;
    receipt.integration_base_head = Some(owner.head.clone());
    if owner.head == receipt.base_head {
        receipt.integration_head = Some(receipt.worker_head.clone());
        receipt.commit_mappings = source_commits
            .into_iter()
            .map(|source| CommitMapping {
                integrated: source.clone(),
                source,
            })
            .collect();
        receipt.detail = format!(
            "prepared exact fast-forward target {} from launch base",
            receipt.worker_head
        );
        receipt.updated_at_unix_ms = now_unix_ms;
        return write_receipt_atomic(receipt_path, receipt, false);
    }

    // A parallel candidate is replayed only in the deterministic host-owned
    // detached worktree. The owner checkout remains untouched until the final
    // verified ff-only merge.
    let checkout = PathBuf::from(&receipt.verification_worktree_path);
    let checkout = prepare_or_recover_verification_checkout(
        repository,
        &checkout,
        &owner.head,
        &receipt.policy_id,
    )??;
    let mut mappings = Vec::with_capacity(source_commits.len());
    for source in source_commits {
        let replayed = git_capture(
            &checkout,
            &[
                "-c",
                "core.hooksPath=/dev/null",
                "-c",
                "commit.gpgSign=false",
                "cherry-pick",
                "--no-edit",
                &source,
            ],
            MERGE_TIMEOUT,
            MAX_GIT_CAPTURE_BYTES,
        )?;
        if !replayed.status.success() {
            return Err(format!(
                "host-isolated replay of source commit {source} conflicted or failed; the original candidate and derived checkout were preserved: {}",
                String::from_utf8_lossy(&replayed.stderr).trim()
            ));
        }
        let integrated = current_owner_state(&checkout)?;
        if integrated.reference.is_some() {
            return Err("host integration checkout unexpectedly attached to a branch".into());
        }
        mappings.push(CommitMapping {
            source,
            integrated: integrated.head,
        });
    }
    if !worktree_has_no_tracked_or_untracked_changes(&checkout)? {
        return Err("host integration replay left its detached checkout dirty".into());
    }
    let integration_head = mappings
        .last()
        .map(|mapping| mapping.integrated.clone())
        .ok_or_else(|| "candidate commit range was empty during host replay".to_string())?;
    receipt.integration_head = Some(integration_head.clone());
    receipt.commit_mappings = mappings;
    receipt.detail = format!(
        "replayed candidate {} onto current owner {} as derived linear target {}",
        receipt.worker_head, owner.head, integration_head
    );
    receipt.updated_at_unix_ms = now_unix_ms;
    write_receipt_atomic(receipt_path, receipt, false)
}

fn linear_commit_range(repository: &Path, base: &str, target: &str) -> Result<Vec<String>, String> {
    let output = git_capture(
        repository,
        &[
            "rev-list",
            "--reverse",
            "--topo-order",
            &format!("{base}..{target}"),
        ],
        GIT_TIMEOUT,
        MAX_GIT_CAPTURE_BYTES,
    )?;
    require_success(&output, "candidate linear commit enumeration")?;
    if output.stdout_truncated {
        return Err("candidate linear commit enumeration exceeded its bound".into());
    }
    let commits = String::from_utf8(output.stdout)
        .map_err(|_| "candidate linear commit enumeration is not UTF-8".to_string())?
        .lines()
        .map(str::to_string)
        .collect::<Vec<_>>();
    if commits.is_empty() || commits.len() > 4_096 {
        return Err("candidate linear commit range is empty or exceeds its bound".into());
    }
    for commit in &commits {
        validate_object_id(commit)?;
    }
    Ok(commits)
}

fn changed_paths_allow_empty(
    repository: &Path,
    base: &str,
    target: &str,
) -> Result<Vec<String>, String> {
    let output = git_capture(
        repository,
        &[
            "diff",
            "--no-renames",
            "--name-only",
            "-z",
            base,
            target,
            "--",
        ],
        GIT_TIMEOUT,
        MAX_CHANGED_PATH_BYTES,
    )?;
    require_success(&output, "owner-advanced changed-path enumeration")?;
    if output.stdout_truncated {
        return Err("owner-advanced changed-path enumeration exceeded its bound".into());
    }
    let paths = parse_nul_paths(&output.stdout, "owner-advanced changed path")?;
    if paths.len() > MAX_CHANGED_PATHS
        || paths.iter().map(String::len).sum::<usize>() > MAX_CHANGED_PATH_BYTES
    {
        return Err("owner-advanced changed-path proof exceeds its bound".into());
    }
    Ok(paths)
}

#[derive(Clone, Debug)]
struct DerivedCandidate {
    base_head: String,
    owner_ref: String,
    worker_head: String,
    worker_ref: String,
    worktree_path: PathBuf,
}

#[derive(Clone, Debug)]
struct OwnerState {
    head: String,
    reference: Option<String>,
}

fn validate_typed_handoff(handoff: &WorktreeHandoff) -> Result<(), String> {
    if handoff.attempt == 0
        || handoff.nonce.len() != 32
        || !handoff
            .nonce
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
        || handoff.original_status != OriginalWorkerStatus::Completed
        || handoff.engine_exit_code != 0
    {
        return Err("worktree handoff is not a successful typed v2 candidate".into());
    }
    Ok(())
}

fn canonical_directory(path: &Path, label: &str) -> Result<PathBuf, String> {
    let canonical = path
        .canonicalize()
        .map_err(|error| format!("could not resolve {label}: {error}"))?;
    let metadata = fs::symlink_metadata(&canonical)
        .map_err(|error| format!("could not inspect {label}: {error}"))?;
    if !metadata.file_type().is_dir() || metadata.file_type().is_symlink() {
        return Err(format!("{label} is not a real directory"));
    }
    Ok(canonical)
}

fn path_string(path: &Path) -> Result<String, String> {
    path.to_str()
        .map(str::to_string)
        .ok_or_else(|| "a reconciliation path is not UTF-8".into())
}

fn select_locator(
    request: &ReconciliationRequest<'_>,
    repository: &Path,
) -> Result<WorktreeLocator, String> {
    let directory = request.completion_dir.join("worktree-locators");
    require_private_directory(&directory, "worktree locator directory")?;
    let relevant_prefix = locator_filename_prefix(request.task_id);
    let mut entries = fs::read_dir(&directory)
        .map_err(|error| format!("could not list worktree locators: {error}"))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| format!("could not inspect a worktree locator entry: {error}"))?;
    entries.sort_by_key(std::fs::DirEntry::file_name);

    let mut total_bytes = 0u64;
    let mut relevant_files = 0usize;
    let mut matching_attempts = Vec::new();
    let mut candidates = Vec::new();
    for entry in entries {
        let path = entry.path();
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        if !name.starts_with(&relevant_prefix) {
            // Other tasks and stale dot-temporary files cannot consume this
            // task's scan budget or prevent its settled handoff from moving.
            continue;
        }
        if !name.ends_with(".json") {
            return Err("task-scoped worktree locator has an unexpected filename".into());
        }
        relevant_files += 1;
        if relevant_files > MAX_LOCATOR_FILES {
            return Err("worktree locator scan exceeds its file-count bound".into());
        }
        let metadata = require_private_regular_file(&path, MAX_LOCATOR_BYTES, "worktree locator")?;
        total_bytes = total_bytes
            .checked_add(metadata.len())
            .ok_or_else(|| "worktree locator byte count overflowed".to_string())?;
        if total_bytes > MAX_LOCATOR_TOTAL_BYTES {
            return Err("worktree locator scan exceeds its byte bound".into());
        }
        let bytes =
            fs::read(&path).map_err(|error| format!("could not read worktree locator: {error}"))?;
        let header: LocatorHeader = serde_json::from_slice(&bytes)
            .map_err(|error| format!("worktree locator header is malformed: {error}"))?;
        if header.task_id != request.task_id {
            continue;
        }
        matching_attempts.push(header.attempt);
        if header.schema_version == 1 {
            // Visible for final-attempt ordering only. Version-one records
            // never become integration candidates.
            continue;
        }
        if header.schema_version != LOCATOR_SCHEMA_VERSION {
            return Err(format!(
                "unsupported locator schema version {} for this task",
                header.schema_version
            ));
        }
        let locator: WorktreeLocator = serde_json::from_slice(&bytes)
            .map_err(|error| format!("typed worktree locator is malformed: {error}"))?;
        validate_locator_identity(&locator, request, repository)?;
        if locator.state == LocatorState::PreservedCandidate {
            candidates.push(locator);
        }
    }
    let max_attempt = matching_attempts
        .into_iter()
        .max()
        .ok_or_else(|| "no locator exists for the typed worktree handoff".to_string())?;
    if max_attempt != request.handoff.attempt {
        return Err("typed worktree handoff is not the final recorded attempt".into());
    }
    if candidates.len() != 1 {
        return Err(format!(
            "expected exactly one preserved worktree candidate, found {}",
            candidates.len()
        ));
    }
    let locator = candidates.remove(0);
    if locator.attempt != request.handoff.attempt || locator.nonce != request.handoff.nonce {
        return Err("completion handoff does not match the candidate attempt and nonce".into());
    }
    validate_candidate_locator(&locator, request, repository)?;
    Ok(locator)
}

pub(crate) fn locator_filename_prefix(task_id: &str) -> String {
    use sha2::{Digest, Sha256};
    let digest = format!("{:x}", Sha256::digest(task_id.as_bytes()));
    format!("worktree-locator-{}-", &digest[..8])
}

/// Return durable fail-closed evidence for a task whose wrapper left locator
/// state but never published a completion envelope. Settled no-work attempts
/// (`not_created`/`retired_clean`) do not hold the job; every other v2 state,
/// malformed task-scoped record, or PID mismatch does.
pub(crate) fn orphan_locator_hold(
    completion_dir: &Path,
    task_id: &str,
    expected_wrapper_pid: Option<u32>,
) -> Result<Option<String>, String> {
    let directory = completion_dir.join("worktree-locators");
    match fs::symlink_metadata(&directory) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(format!(
                "could not inspect worktree locator directory: {error}"
            ));
        }
        Ok(_) => require_private_directory(&directory, "worktree locator directory")?,
    }
    let prefix = locator_filename_prefix(task_id);
    let mut relevant = 0usize;
    let mut total_bytes = 0u64;
    let mut held = Vec::new();
    for entry in fs::read_dir(&directory)
        .map_err(|error| format!("could not list worktree locators: {error}"))?
    {
        let entry = entry.map_err(|error| format!("could not inspect locator entry: {error}"))?;
        let Some(name) = entry.file_name().to_str().map(str::to_string) else {
            continue;
        };
        if !name.starts_with(&prefix) || !name.ends_with(".json") {
            continue;
        }
        relevant += 1;
        if relevant > MAX_LOCATOR_FILES {
            return Ok(Some(
                "task-scoped locator count exceeded its recovery bound".into(),
            ));
        }
        let path = entry.path();
        let metadata =
            match require_private_regular_file(&path, MAX_LOCATOR_BYTES, "orphan worktree locator")
            {
                Ok(metadata) => metadata,
                Err(error) => {
                    held.push(error);
                    continue;
                }
            };
        total_bytes = total_bytes.saturating_add(metadata.len());
        if total_bytes > MAX_LOCATOR_TOTAL_BYTES {
            return Ok(Some(
                "task-scoped locator bytes exceeded their recovery bound".into(),
            ));
        }
        let locator = fs::read(&path)
            .map_err(|error| format!("could not read orphan worktree locator: {error}"))
            .and_then(|bytes| {
                serde_json::from_slice::<WorktreeLocator>(&bytes)
                    .map_err(|error| format!("orphan worktree locator is malformed: {error}"))
            });
        let locator = match locator {
            Ok(locator) => locator,
            Err(error) => {
                held.push(error);
                continue;
            }
        };
        if locator.schema_version != LOCATOR_SCHEMA_VERSION
            || locator.kind != LOCATOR_KIND
            || locator.task_id != task_id
        {
            held.push("task-scoped locator has the wrong typed identity".into());
            continue;
        }
        if expected_wrapper_pid.is_some_and(|pid| pid != locator.wrapper_pid) {
            held.push(format!(
                "locator attempt {} belongs to wrapper PID {}, not persisted PID {}",
                locator.attempt,
                locator.wrapper_pid,
                expected_wrapper_pid.unwrap_or_default()
            ));
            continue;
        }
        if !matches!(
            locator.state,
            LocatorState::RetiredClean | LocatorState::NotCreated
        ) {
            held.push(format!(
                "locator attempt {} remains {:?} at {}",
                locator.attempt, locator.state, locator.worktree_path
            ));
        }
    }
    if held.is_empty() {
        Ok(None)
    } else {
        Ok(Some(held.join("; ")))
    }
}

fn validate_locator_identity(
    locator: &WorktreeLocator,
    request: &ReconciliationRequest<'_>,
    repository: &Path,
) -> Result<(), String> {
    if locator.schema_version != LOCATOR_SCHEMA_VERSION || locator.kind != LOCATOR_KIND {
        return Err("worktree locator has the wrong typed schema or kind".into());
    }
    if locator.task_id != request.task_id
        || locator.task_id.is_empty()
        || locator.task_id.len() > 240
        || locator.attempt == 0
        || locator.wrapper_pid == 0
        || locator.nonce.len() != 32
        || !locator
            .nonce
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
    {
        return Err("worktree locator identity is invalid".into());
    }
    if locator.created_at_unix_ms == 0 || locator.updated_at_unix_ms < locator.created_at_unix_ms {
        return Err("worktree locator timestamps are invalid".into());
    }
    validate_object_id(&locator.base_head)?;
    if let Some(owner_ref) = locator.owner_ref.as_deref() {
        validate_branch_ref(owner_ref)?;
    }
    if let Some(worker_ref) = locator.worker_ref.as_deref() {
        validate_branch_ref(worker_ref)?;
    }
    if let Some(worker_head) = locator.worker_head.as_deref() {
        validate_object_id(worker_head)?;
    }
    if locator.repository != path_string(repository)? {
        return Err("locator repository does not equal the host-selected repository".into());
    }
    if locator.worktree_name.is_empty()
        || locator.worktree_name.len() > 128
        || !locator
            .worktree_name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
    {
        return Err("worktree locator name is unsafe".into());
    }
    let locator_path = Path::new(&locator.worktree_path);
    if !locator_path.is_absolute() || locator.worktree_path.len() > 4096 {
        return Err("worktree locator path is not a bounded absolute path".into());
    }
    match locator.state {
        LocatorState::Prepared => {
            if locator.signal.is_some()
                || locator.worker_ref.is_some()
                || locator.worker_head.is_some()
            {
                return Err("prepared locator carries terminal metadata".into());
            }
        }
        LocatorState::Interrupted => {
            if !matches!(
                locator.signal.as_deref(),
                Some("TERM" | "INT" | "HUP" | "EXIT")
            ) {
                return Err("interrupted locator has an invalid signal".into());
            }
        }
        LocatorState::NotCreated => {
            if locator.signal.is_some()
                || locator.worker_ref.is_some()
                || locator.worker_head.is_some()
            {
                return Err("not-created locator carries worker metadata".into());
            }
        }
        LocatorState::RetiredClean | LocatorState::PreservedCandidate => {
            if locator.signal.is_some()
                || locator.worker_ref.is_none()
                || locator.worker_head.is_none()
            {
                return Err(
                    "settled locator is missing or carries invalid terminal metadata".into(),
                );
            }
        }
        LocatorState::PreservedDirty => {
            if locator.signal.is_some() {
                return Err("preserved-dirty locator carries a signal".into());
            }
        }
    }
    Ok(())
}

fn validate_candidate_locator(
    locator: &WorktreeLocator,
    request: &ReconciliationRequest<'_>,
    repository: &Path,
) -> Result<(), String> {
    if locator.state != LocatorState::PreservedCandidate || locator.signal.is_some() {
        return Err("worktree locator is not a settled candidate".into());
    }
    let Some(worker) = request.deputy.worker else {
        return Err("persisted deputy has no worker identity to prove gone".into());
    };
    if worker.pid != locator.wrapper_pid {
        return Err("candidate locator wrapper PID does not match the persisted worker".into());
    }
    let owner_ref = locator
        .owner_ref
        .as_deref()
        .ok_or_else(|| "candidate launch owner ref is detached".to_string())?;
    validate_branch_ref(owner_ref)?;
    let worker_ref = locator
        .worker_ref
        .as_deref()
        .ok_or_else(|| "candidate worker ref is detached".to_string())?;
    validate_branch_ref(worker_ref)?;
    let worker_head = locator
        .worker_head
        .as_deref()
        .ok_or_else(|| "candidate worker head is missing".to_string())?;
    validate_object_id(worker_head)?;
    if worker_head == locator.base_head {
        return Err("candidate worker head did not advance from its base".into());
    }
    let locator_path = Path::new(&locator.worktree_path);
    let expected = repository
        .join(".claude")
        .join("worktrees")
        .join(&locator.worktree_name);
    require_no_symlink_components(repository, &expected)?;
    let expected = canonical_directory(&expected, "candidate worktree")?;
    let actual = canonical_directory(locator_path, "locator worktree")?;
    if actual != expected {
        return Err("locator worktree is not the expected isolated checkout".into());
    }
    Ok(())
}

fn validate_object_id(value: &str) -> Result<(), String> {
    if !matches!(value.len(), 40 | 64)
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
    {
        return Err("Git object id is not canonical lowercase hex".into());
    }
    Ok(())
}

fn validate_branch_ref(value: &str) -> Result<(), String> {
    if !value.starts_with("refs/heads/")
        || value.len() > 512
        || value.contains("..")
        || value.contains("@{")
        || value.ends_with('.')
        || value.ends_with('/')
        || value.bytes().any(|byte| {
            byte.is_ascii_control()
                || matches!(byte, b' ' | b'~' | b'^' | b':' | b'?' | b'*' | b'[' | b'\\')
        })
    {
        return Err("Git branch ref is unsafe".into());
    }
    Ok(())
}

fn require_private_directory(path: &Path, label: &str) -> Result<(), String> {
    let metadata = fs::symlink_metadata(path)
        .map_err(|error| format!("could not inspect {label}: {error}"))?;
    if metadata.file_type().is_symlink() || !metadata.file_type().is_dir() {
        return Err(format!("{label} is not a real directory"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if metadata.mode() & 0o077 != 0 {
            return Err(format!("{label} is not private"));
        }
    }
    Ok(())
}

fn require_private_regular_file(
    path: &Path,
    maximum: u64,
    label: &str,
) -> Result<fs::Metadata, String> {
    let metadata = fs::symlink_metadata(path)
        .map_err(|error| format!("could not inspect {label}: {error}"))?;
    if metadata.file_type().is_symlink() || !metadata.file_type().is_file() {
        return Err(format!("{label} is not a regular file"));
    }
    if metadata.len() > maximum {
        return Err(format!("{label} exceeds its byte bound"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if metadata.mode() & 0o077 != 0 {
            return Err(format!("{label} is not private"));
        }
    }
    Ok(metadata)
}

fn require_no_symlink_components(root: &Path, target: &Path) -> Result<(), String> {
    let relative = target
        .strip_prefix(root)
        .map_err(|_| "worktree path escaped the selected repository".to_string())?;
    let mut current = root.to_path_buf();
    for component in relative.components() {
        let Component::Normal(component) = component else {
            return Err("worktree path contains a non-normal component".into());
        };
        current.push(component);
        let metadata = fs::symlink_metadata(&current)
            .map_err(|error| format!("could not inspect worktree path component: {error}"))?;
        if metadata.file_type().is_symlink() {
            return Err("worktree path contains a symlink component".into());
        }
    }
    Ok(())
}

fn git_common_directory(repository: &Path) -> Result<PathBuf, String> {
    let output = git_capture(
        repository,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
        GIT_TIMEOUT,
        16 * 1024,
    )?;
    require_success(&output, "Git common-directory resolution")?;
    let value = parse_single_line(&output.stdout, "Git common directory")?;
    canonical_directory(Path::new(value), "Git common directory")
}

fn acquire_repository_lock(common_git_dir: &Path) -> Result<AdvisoryLock, String> {
    let path = common_git_dir.join("eevee-deputy-reconciliation.lock");
    #[cfg(unix)]
    {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        use std::os::unix::io::AsRawFd;
        let mut options = OpenOptions::new();
        options
            .read(true)
            .write(true)
            .create(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC);
        let file = options
            .open(&path)
            .map_err(|error| format!("could not open repository reconciliation lock: {error}"))?;
        let metadata = file.metadata().map_err(|error| {
            format!("could not inspect repository reconciliation lock: {error}")
        })?;
        if !metadata.file_type().is_file() {
            return Err("repository reconciliation lock is not a regular file".into());
        }
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).map_err(|error| {
            format!("could not restrict repository reconciliation lock: {error}")
        })?;
        let deadline = Instant::now() + LOCK_TIMEOUT;
        loop {
            let result = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
            if result == 0 {
                return Ok(AdvisoryLock { file });
            }
            let error = std::io::Error::last_os_error();
            let raw = error.raw_os_error();
            if raw != Some(libc::EWOULDBLOCK) && raw != Some(libc::EAGAIN) {
                return Err(format!("could not lock repository reconciliation: {error}"));
            }
            if Instant::now() >= deadline {
                return Err("repository reconciliation lock timed out".into());
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        Err("repository reconciliation locking is unavailable on this platform".into())
    }
}

fn list_worktrees(repository: &Path) -> Result<Vec<GitWorktree>, String> {
    let output = git_capture(
        repository,
        &["worktree", "list", "--porcelain", "-z"],
        GIT_TIMEOUT,
        MAX_GIT_CAPTURE_BYTES,
    )?;
    require_success(&output, "Git worktree enumeration")?;
    if output.stdout_truncated {
        return Err("Git worktree enumeration exceeded its byte bound".into());
    }
    let mut result = Vec::new();
    for record in output
        .stdout
        .split(|byte| *byte == 0)
        .collect::<Vec<_>>()
        .split(|field| field.is_empty())
    {
        if record.is_empty() {
            continue;
        }
        let mut path = None;
        let mut head = None;
        let mut branch = None;
        let mut locked = false;
        let mut prunable = false;
        for field in record {
            let field = std::str::from_utf8(field)
                .map_err(|_| "Git worktree record is not UTF-8".to_string())?;
            if let Some(value) = field.strip_prefix("worktree ") {
                let value = PathBuf::from(value);
                if !value.is_absolute() {
                    return Err("Git worktree record path is not absolute".into());
                }
                path = Some(value);
            } else if let Some(value) = field.strip_prefix("HEAD ") {
                validate_object_id(value)?;
                head = Some(value.to_string());
            } else if let Some(value) = field.strip_prefix("branch ") {
                validate_branch_ref(value)?;
                branch = Some(value.to_string());
            } else if matches!(field, "detached" | "bare") {
                // A candidate still fails below when it lacks a branch.
            } else if field == "locked" || field.starts_with("locked ") {
                locked = true;
            } else if field == "prunable" || field.starts_with("prunable ") {
                prunable = true;
            } else {
                return Err(format!("unrecognized Git worktree field `{field}`"));
            }
        }
        result.push(GitWorktree {
            path: path.ok_or_else(|| "Git worktree record omitted its path".to_string())?,
            head: head.ok_or_else(|| "Git worktree record omitted its HEAD".to_string())?,
            branch,
            locked,
            prunable,
        });
    }
    if result.is_empty() {
        return Err("Git reported no worktrees for the selected repository".into());
    }
    Ok(result)
}

fn validate_and_derive_candidate(
    request: &ReconciliationRequest<'_>,
    repository: &Path,
    locator: &WorktreeLocator,
    worktrees: &[GitWorktree],
    receipt_exists: bool,
) -> Result<DerivedCandidate, String> {
    let locator_worktree =
        canonical_directory(Path::new(&locator.worktree_path), "candidate worktree")?;
    let owners = worktrees
        .iter()
        .filter(|worktree| {
            worktree.path == repository
                || worktree
                    .path
                    .canonicalize()
                    .is_ok_and(|path| path == repository)
        })
        .collect::<Vec<_>>();
    let workers = worktrees
        .iter()
        .filter(|worktree| {
            worktree.path == locator_worktree
                || worktree
                    .path
                    .canonicalize()
                    .is_ok_and(|path| path == locator_worktree)
        })
        .collect::<Vec<_>>();
    if owners.len() != 1 || workers.len() != 1 {
        return Err("Git did not re-derive exactly one owner and one candidate worktree".into());
    }
    let owner = owners[0];
    let worker = workers[0];
    if owner.locked || owner.prunable || worker.locked || worker.prunable {
        return Err("owner or candidate worktree is locked or prunable".into());
    }
    let owner_ref = locator.owner_ref.as_deref().unwrap_or_default();
    let worker_ref = locator.worker_ref.as_deref().unwrap_or_default();
    let worker_head = locator.worker_head.as_deref().unwrap_or_default();
    if owner.branch.as_deref() != Some(owner_ref) {
        return Err("owner symbolic ref no longer equals the locator launch ref".into());
    }
    let owner_descends_from_base = git_capture(
        repository,
        &[
            "merge-base",
            "--is-ancestor",
            &locator.base_head,
            &owner.head,
        ],
        GIT_TIMEOUT,
        64 * 1024,
    )?;
    if !owner_descends_from_base.status.success() && (!receipt_exists || owner.head != worker_head)
    {
        return Err("owner HEAD no longer descends from the locator launch base".into());
    }
    if worker.branch.as_deref() != Some(worker_ref) || worker.head != worker_head {
        return Err("candidate ref or HEAD does not equal its settled locator values".into());
    }
    if request.handoff.attempt != locator.attempt || request.handoff.nonce != locator.nonce {
        return Err("candidate does not match the typed completion identity".into());
    }
    let derived = DerivedCandidate {
        base_head: locator.base_head.clone(),
        owner_ref: owner_ref.to_string(),
        worker_head: worker_head.to_string(),
        worker_ref: worker_ref.to_string(),
        worktree_path: locator_worktree,
    };
    validate_worker_repository_state(repository, &derived)?;
    Ok(derived)
}

fn validate_worker_repository_state(
    repository: &Path,
    candidate: &DerivedCandidate,
) -> Result<(), String> {
    let status = git_capture(
        &candidate.worktree_path,
        &["status", "--porcelain=v2", "-z", "--untracked-files=all"],
        GIT_TIMEOUT,
        MAX_GIT_CAPTURE_BYTES,
    )?;
    require_success(&status, "candidate status")?;
    if status.stdout_truncated || !status.stdout.is_empty() {
        return Err("candidate worktree is dirty, unmerged, or has untracked files".into());
    }
    let ignored = git_capture(
        &candidate.worktree_path,
        &[
            "ls-files",
            "--others",
            "--ignored",
            "--exclude-standard",
            "-z",
            "--",
        ],
        GIT_TIMEOUT,
        MAX_GIT_CAPTURE_BYTES,
    )?;
    require_success(&ignored, "candidate ignored-file scan")?;
    if ignored.stdout_truncated || !ignored.stdout.is_empty() {
        return Err("candidate worktree contains ignored files".into());
    }
    let ancestor = git_capture(
        repository,
        &[
            "merge-base",
            "--is-ancestor",
            &candidate.base_head,
            &candidate.worker_head,
        ],
        GIT_TIMEOUT,
        64 * 1024,
    )?;
    if !ancestor.status.success() {
        return Err("candidate base is not an ancestor of worker HEAD".into());
    }
    let commits = git_capture(
        repository,
        &[
            "rev-list",
            "--parents",
            &format!("{}..{}", candidate.base_head, candidate.worker_head),
        ],
        GIT_TIMEOUT,
        MAX_GIT_CAPTURE_BYTES,
    )?;
    require_success(&commits, "candidate commit graph inspection")?;
    if commits.stdout_truncated || commits.stdout.is_empty() {
        return Err("candidate commit range is empty or exceeded its bound".into());
    }
    for line in commits
        .stdout
        .split(|byte| *byte == b'\n')
        .filter(|line| !line.is_empty())
    {
        let line = std::str::from_utf8(line)
            .map_err(|_| "candidate commit graph is not UTF-8".to_string())?;
        if line.split_whitespace().count() != 2 {
            return Err("candidate range contains a merge commit or malformed parent graph".into());
        }
    }
    Ok(())
}

fn current_owner_state(repository: &Path) -> Result<OwnerState, String> {
    let head = git_capture(
        repository,
        &["rev-parse", "--verify", "HEAD"],
        GIT_TIMEOUT,
        4096,
    )?;
    require_success(&head, "owner HEAD inspection")?;
    let head = parse_single_line(&head.stdout, "owner HEAD")?.to_string();
    validate_object_id(&head)?;
    let reference = git_capture(
        repository,
        &["symbolic-ref", "--quiet", "HEAD"],
        GIT_TIMEOUT,
        4096,
    )?;
    let reference = if reference.status.success() {
        let value = parse_single_line(&reference.stdout, "owner symbolic ref")?.to_string();
        validate_branch_ref(&value)?;
        Some(value)
    } else {
        None
    };
    Ok(OwnerState { head, reference })
}

fn parse_single_line<'a>(bytes: &'a [u8], label: &str) -> Result<&'a str, String> {
    let value = std::str::from_utf8(bytes)
        .map_err(|_| format!("{label} is not UTF-8"))?
        .trim();
    if value.is_empty() || value.contains(['\r', '\n', '\0']) {
        return Err(format!("{label} is empty or multiline"));
    }
    Ok(value)
}

fn changed_paths(repository: &Path, base: &str, target: &str) -> Result<Vec<String>, String> {
    let output = git_capture(
        repository,
        &[
            "diff",
            "--no-renames",
            "--name-only",
            "-z",
            base,
            target,
            "--",
        ],
        GIT_TIMEOUT,
        MAX_CHANGED_PATH_BYTES,
    )?;
    require_success(&output, "candidate changed-path enumeration")?;
    if output.stdout_truncated {
        return Err("candidate changed-path enumeration exceeded its byte bound".into());
    }
    let paths = parse_nul_paths(&output.stdout, "candidate changed path")?;
    if paths.is_empty() {
        return Err("candidate commit changed no paths".into());
    }
    if paths.len() > MAX_CHANGED_PATHS
        || paths.iter().map(String::len).sum::<usize>() > MAX_CHANGED_PATH_BYTES
    {
        return Err("candidate changed-path proof exceeds its bound".into());
    }
    let ignorecase = git_boolean_config(repository, "core.ignorecase")?;
    let mut folded = HashSet::new();
    for path in &paths {
        validate_repository_relative_path(path)?;
        let key = if ignorecase {
            path.to_lowercase()
        } else {
            path.clone()
        };
        if !folded.insert(key) {
            return Err(
                "candidate contains a case-only transition or folded path collision".into(),
            );
        }
    }
    Ok(paths)
}

fn validate_candidate_path_types(
    repository: &Path,
    base: &str,
    target: &str,
    changed: &[String],
) -> Result<(), String> {
    let output = git_capture(
        repository,
        &["diff", "--raw", "--no-renames", "-z", base, target, "--"],
        GIT_TIMEOUT,
        MAX_GIT_CAPTURE_BYTES,
    )?;
    require_success(&output, "candidate raw-tree inspection")?;
    if output.stdout_truncated {
        return Err("candidate raw-tree inspection exceeded its byte bound".into());
    }
    let fields = output.stdout.split(|byte| *byte == 0).collect::<Vec<_>>();
    let mut index = 0usize;
    let mut raw_paths = BTreeSet::new();
    while index < fields.len() {
        if fields[index].is_empty() {
            index += 1;
            continue;
        }
        let header = std::str::from_utf8(fields[index])
            .map_err(|_| "candidate raw-tree header is not UTF-8".to_string())?;
        index += 1;
        if !header.starts_with(':') || index >= fields.len() {
            return Err("candidate raw-tree record is malformed".into());
        }
        let metadata = header[1..].split_whitespace().collect::<Vec<_>>();
        if metadata.len() < 5 {
            return Err("candidate raw-tree metadata is incomplete".into());
        }
        for mode in [&metadata[0], &metadata[1]] {
            if matches!(*mode, "120000" | "160000") {
                return Err("candidate changes a symlink or submodule path".into());
            }
        }
        let path = std::str::from_utf8(fields[index])
            .map_err(|_| "candidate raw-tree path is not UTF-8".to_string())?
            .to_string();
        index += 1;
        validate_repository_relative_path(&path)?;
        raw_paths.insert(path);
    }
    if raw_paths != changed.iter().cloned().collect() {
        return Err("candidate path and raw-tree proofs disagree".into());
    }
    for path in changed {
        reject_symlink_or_ambiguous_owner_ancestors(repository, path)?;
    }
    Ok(())
}

fn prove_no_owner_overlap(repository: &Path, changed: &[String]) -> Result<(), String> {
    let ignorecase = git_boolean_config(repository, "core.ignorecase")?;
    let status = git_capture(
        repository,
        &[
            "status",
            "--porcelain=v2",
            "-z",
            "--untracked-files=all",
            "--ignored=no",
        ],
        GIT_TIMEOUT,
        MAX_GIT_CAPTURE_BYTES,
    )?;
    require_success(&status, "owner status proof")?;
    if status.stdout_truncated {
        return Err("owner status proof exceeded its byte bound".into());
    }
    let mut owner_paths = parse_porcelain_v2_paths(&status.stdout)?;
    let ignored = selective_ignored_paths(repository, changed)?;
    owner_paths.extend(ignored);
    if owner_paths.len() > MAX_CHANGED_PATHS * 2
        || owner_paths.iter().map(String::len).sum::<usize>() > MAX_CHANGED_PATH_BYTES * 2
    {
        return Err("owner overlap proof exceeds its bound".into());
    }
    for owner in &owner_paths {
        validate_repository_relative_path(owner)?;
    }
    if let Some((candidate, owner)) = first_overlap(changed, &owner_paths, ignorecase) {
        return Err(format!(
            "owner path `{owner}` overlaps candidate path `{candidate}`"
        ));
    }
    Ok(())
}

fn selective_ignored_paths(repository: &Path, changed: &[String]) -> Result<Vec<String>, String> {
    let mut ignored = BTreeSet::new();
    for batch in changed.chunks(64) {
        let mut arguments = vec![
            "--literal-pathspecs".to_string(),
            "ls-files".into(),
            "--others".into(),
            "--ignored".into(),
            "--exclude-standard".into(),
            "-z".into(),
            "--".into(),
        ];
        arguments.extend(batch.iter().cloned());
        let output = git_capture_owned(
            repository,
            &arguments,
            GIT_TIMEOUT,
            MAX_GIT_CAPTURE_BYTES,
            None,
        )?;
        require_success(&output, "selective owner ignored-path proof")?;
        if output.stdout_truncated {
            return Err("selective owner ignored-path proof exceeded its byte bound".into());
        }
        ignored.extend(parse_nul_paths(&output.stdout, "owner ignored path")?);
    }

    // `ls-files -- <child>` catches exact and descendant ignored paths but not
    // an ignored non-directory ancestor. Query only those exact ancestors;
    // recursively listing their siblings would turn node_modules/dist into
    // false overlap across unrelated candidate files.
    let mut questionable_ancestors = BTreeSet::new();
    for path in changed {
        let mut ancestor = PathBuf::new();
        let components = Path::new(path).components().collect::<Vec<_>>();
        for component in components.iter().take(components.len().saturating_sub(1)) {
            let Component::Normal(component) = component else {
                return Err("candidate path contains a non-normal component".into());
            };
            ancestor.push(component);
            let absolute = repository.join(&ancestor);
            match fs::symlink_metadata(&absolute) {
                Ok(metadata)
                    if metadata.file_type().is_symlink() || !metadata.file_type().is_dir() =>
                {
                    questionable_ancestors.insert(path_string(&ancestor)?);
                }
                Ok(_) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => {
                    return Err(format!("could not inspect owner path ancestor: {error}"));
                }
            }
        }
    }
    if !questionable_ancestors.is_empty() {
        let input = questionable_ancestors
            .iter()
            .flat_map(|path| path.as_bytes().iter().copied().chain(std::iter::once(0)))
            .collect::<Vec<_>>();
        let output = git_capture_owned(
            repository,
            &["check-ignore".into(), "-z".into(), "--stdin".into()],
            GIT_TIMEOUT,
            MAX_GIT_CAPTURE_BYTES,
            Some(&input),
        )?;
        // check-ignore returns 1 when none matched; both 0 and 1 are complete.
        if !matches!(output.status.code(), Some(0 | 1)) || output.stdout_truncated {
            return Err("ignored ancestor proof was incomplete".into());
        }
        ignored.extend(parse_nul_paths(&output.stdout, "ignored owner ancestor")?);
    }
    Ok(ignored.into_iter().collect())
}

fn reject_symlink_or_ambiguous_owner_ancestors(
    repository: &Path,
    relative: &str,
) -> Result<(), String> {
    let components = Path::new(relative).components().collect::<Vec<_>>();
    let mut current = repository.to_path_buf();
    for (index, component) in components.iter().enumerate() {
        let Component::Normal(component) = component else {
            return Err("candidate path contains a non-normal component".into());
        };
        current.push(component);
        match fs::symlink_metadata(&current) {
            Ok(metadata) if metadata.file_type().is_symlink() => {
                return Err("candidate path crosses an owner symlink".into());
            }
            Ok(metadata) if index + 1 < components.len() && !metadata.file_type().is_dir() => {
                return Err("candidate path crosses an owner non-directory ancestor".into());
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(format!("could not inspect candidate path type: {error}")),
        }
    }
    Ok(())
}

fn validate_repository_relative_path(path: &str) -> Result<(), String> {
    if path.is_empty() || path.len() > 4096 || Path::new(path).is_absolute() || path.contains('\0')
    {
        return Err("Git path is empty, absolute, or exceeds its bound".into());
    }
    for component in Path::new(path).components() {
        let Component::Normal(value) = component else {
            return Err("Git path contains a non-normal component".into());
        };
        if value.to_string_lossy().eq_ignore_ascii_case(".git") {
            return Err("candidate path contains a .git component".into());
        }
    }
    Ok(())
}

fn first_overlap<'a>(
    candidates: &'a [String],
    owners: &'a [String],
    ignorecase: bool,
) -> Option<(&'a str, &'a str)> {
    for candidate in candidates {
        let candidate_key = if ignorecase {
            candidate.to_lowercase()
        } else {
            candidate.clone()
        };
        for owner in owners {
            let owner_key = if ignorecase {
                owner.to_lowercase()
            } else {
                owner.clone()
            };
            if candidate_key == owner_key
                || candidate_key
                    .strip_prefix(&owner_key)
                    .is_some_and(|rest| rest.starts_with('/'))
                || owner_key
                    .strip_prefix(&candidate_key)
                    .is_some_and(|rest| rest.starts_with('/'))
            {
                return Some((candidate, owner));
            }
        }
    }
    None
}

fn parse_nul_paths(bytes: &[u8], label: &str) -> Result<Vec<String>, String> {
    bytes
        .split(|byte| *byte == 0)
        .filter(|field| !field.is_empty())
        .map(|field| {
            let value = std::str::from_utf8(field)
                .map_err(|_| format!("{label} is not UTF-8"))?
                .to_string();
            validate_repository_relative_path(&value)?;
            Ok(value)
        })
        .collect()
}

fn parse_porcelain_v2_paths(bytes: &[u8]) -> Result<Vec<String>, String> {
    let fields = bytes.split(|byte| *byte == 0).collect::<Vec<_>>();
    let mut index = 0usize;
    let mut paths = Vec::new();
    while index < fields.len() {
        if fields[index].is_empty() {
            index += 1;
            continue;
        }
        let record = std::str::from_utf8(fields[index])
            .map_err(|_| "owner porcelain status is not UTF-8".to_string())?;
        index += 1;
        if let Some(path) = record.strip_prefix("? ") {
            paths.push(path.to_string());
            continue;
        }
        if let Some(path) = record.strip_prefix("! ") {
            paths.push(path.to_string());
            continue;
        }
        let kind = record
            .as_bytes()
            .first()
            .copied()
            .ok_or_else(|| "empty owner porcelain record".to_string())?;
        let field_count = match kind {
            b'1' => 9,
            b'2' => 10,
            b'u' => 11,
            _ => return Err("owner porcelain status contains an unknown record".into()),
        };
        let parts = record.splitn(field_count, ' ').collect::<Vec<_>>();
        if parts.len() != field_count {
            return Err("owner porcelain status record is incomplete".into());
        }
        if matches!(kind, b'1' | b'2' | b'u')
            && parts
                .get(2)
                .is_some_and(|submodule| !submodule.starts_with('N'))
        {
            return Err("owner status contains a submodule transition".into());
        }
        paths.push(parts[field_count - 1].to_string());
        if kind == b'2' {
            if index >= fields.len() || fields[index].is_empty() {
                return Err("owner rename status omitted its source path".into());
            }
            paths.push(
                std::str::from_utf8(fields[index])
                    .map_err(|_| "owner rename source is not UTF-8".to_string())?
                    .to_string(),
            );
            index += 1;
        }
    }
    Ok(paths)
}

fn git_boolean_config(repository: &Path, key: &str) -> Result<bool, String> {
    let output = git_capture(repository, &["config", "--bool", key], GIT_TIMEOUT, 4096)?;
    require_success(&output, "Git boolean configuration")?;
    match parse_single_line(&output.stdout, "Git boolean configuration")? {
        "true" => Ok(true),
        "false" => Ok(false),
        _ => Err("Git boolean configuration returned a non-boolean value".into()),
    }
}

fn verification_policy(
    workspace: &DeputyWorkspace,
    repository: &Path,
) -> Result<VerificationPolicy, String> {
    match workspace {
        DeputyWorkspace::Eevee => eevee_verification_policy(repository),
        DeputyWorkspace::Repository { name } if name == "Meridian" => {
            meridian_verification_policy(repository)
        }
        DeputyWorkspace::Repository { name } => {
            local_repository_verification_policy(repository, name)
        }
    }
}

fn local_repository_verification_policy(
    repository: &Path,
    name: &str,
) -> Result<VerificationPolicy, String> {
    if repository.file_name().and_then(OsStr::to_str) != Some(name) {
        return Err(format!(
            "registered repository identity `{name}` does not match the selected repository"
        ));
    }
    let git = trusted_executable(&[PathBuf::from("/usr/bin/git")], "system Git")?;
    let root = path_string(repository)?;
    Ok(VerificationPolicy {
        id: LOCAL_REPOSITORY_POLICY_ID.into(),
        steps: vec![
            step(&root, &git, &["rev-parse", "--verify", "HEAD^{commit}"], 15),
            step(
                &root,
                &git,
                &[
                    "diff",
                    "--check",
                    "--no-ext-diff",
                    LOCAL_REPOSITORY_BASE_RANGE_ARG,
                    "--",
                ],
                30,
            ),
            step(&root, &git, &["fsck", "--strict", "--no-dangling"], 60),
            step(&root, &git, &["diff", "--quiet", "--no-ext-diff"], 15),
            step(
                &root,
                &git,
                &["diff", "--cached", "--quiet", "--no-ext-diff"],
                15,
            ),
        ],
        outer_timeout: OUTER_LOCAL_REPOSITORY_TIMEOUT,
    })
}

fn eevee_verification_policy(repository: &Path) -> Result<VerificationPolicy, String> {
    if repository.file_name().and_then(OsStr::to_str) != Some("E.E.V.E.E") {
        return Err(
            "Eevee verification policy does not match the selected repository identity".into(),
        );
    }
    let npm = trusted_npm_executable()?;
    let cargo = trusted_executable(
        &[
            PathBuf::from("/Users/connorrivera/.cargo/bin/cargo"),
            PathBuf::from("/opt/homebrew/bin/cargo"),
            PathBuf::from("/usr/local/bin/cargo"),
        ],
        "cargo",
    )?;
    let uv = trusted_executable(&[PathBuf::from("/opt/homebrew/bin/uv")], "uv")?;
    let bash = trusted_executable(&[PathBuf::from("/bin/bash")], "bash")?;
    let root = path_string(repository)?;
    let ui = path_string(&repository.join("apps/desktop/ui"))?;
    let rankforge = path_string(&repository.join("apps/rankforge"))?;
    for directory in [&ui, &rankforge] {
        canonical_directory(Path::new(directory), "verification working directory")?;
    }
    let mut steps = vec![
        step(&ui, &npm, &["run", "typecheck"], 180),
        step(&ui, &npm, &["run", "lint"], 180),
        step(&ui, &npm, &["test"], 600),
        step(&ui, &npm, &["run", "build"], 300),
        step(&root, &cargo, &["fmt", "--all", "--", "--check"], 120),
        step(
            &root,
            &cargo,
            &[
                "clippy",
                "--locked",
                "--workspace",
                "--all-targets",
                "--all-features",
                "--",
                "-D",
                "warnings",
            ],
            900,
        ),
        step(
            &root,
            &cargo,
            &["test", "--locked", "--workspace", "--all-features"],
            1_200,
        ),
        step(
            &rankforge,
            &uv,
            &[
                "run",
                "--offline",
                "--with",
                "pytest",
                "pytest",
                "-q",
                "tests",
            ],
            600,
        ),
    ];
    let shell_tests = [
        ("test_project_health_report.sh", 120),
        ("test_eevee_autonomy_launchagent.sh", 120),
        ("test_eevee_scheduler_launchagent.sh", 120),
        ("test_eevee_imessage_launchagent.sh", 120),
        ("test_reload_binary_launchagents.sh", 120),
        ("test_state_dir_is_single.sh", 120),
        ("test_agenda_probe.sh", 300),
        ("test_desktop_info_plist_grants_vault_access.sh", 120),
        ("test_eevee_claude_agent.sh", 300),
        ("test_build_and_run_contract.sh", 120),
    ];
    for (name, timeout) in shell_tests {
        let script = repository.join("script/tests").join(name);
        let metadata = fs::symlink_metadata(&script)
            .map_err(|error| format!("verification script `{name}` is unavailable: {error}"))?;
        if metadata.file_type().is_symlink() || !metadata.file_type().is_file() {
            return Err(format!(
                "verification script `{name}` is not a regular file"
            ));
        }
        steps.push(step(
            &root,
            &bash,
            &[path_string(&script)?.as_str()],
            timeout,
        ));
    }
    Ok(VerificationPolicy {
        id: "eevee_v1".into(),
        steps,
        outer_timeout: OUTER_EEVEE_TIMEOUT,
    })
}

fn meridian_verification_policy(repository: &Path) -> Result<VerificationPolicy, String> {
    if repository.file_name().and_then(OsStr::to_str) != Some("Meridian") {
        return Err(
            "Meridian verification policy does not match the selected repository identity".into(),
        );
    }
    let npm = trusted_npm_executable()?;
    let expected_prisma = repository.join("node_modules/.bin/prisma");
    let prisma = trusted_executable(&[expected_prisma], "Meridian local Prisma")?;
    let node = trusted_executable(
        &[
            PathBuf::from("/Users/connorrivera/.hermes/node/bin/node"),
            PathBuf::from("/opt/homebrew/bin/node"),
            PathBuf::from("/usr/local/bin/node"),
        ],
        "Node.js",
    )?;
    let root = path_string(repository)?;
    // `tsx`'s CLI opens a Unix-domain IPC listener even for a one-shot file.
    // Exact verification denies all networking, including local sockets. Node's
    // supported import hook executes the same TypeScript entrypoint without an
    // IPC server, keeping the verifier both functional and network-isolated.
    let mut first_data = step(
        &root,
        &node,
        &["--import", "tsx", "scripts/verify-data.ts"],
        180,
    );
    first_data.compare_stdout_group = Some("meridian_verify_data".into());
    let mut second_data = first_data.clone();
    second_data.compare_stdout_group = Some("meridian_verify_data".into());
    Ok(VerificationPolicy {
        id: "meridian_v1".into(),
        steps: vec![
            step(&root, &prisma, &["generate"], 180),
            step(&root, &npm, &["run", "typecheck"], 300),
            step(&root, &npm, &["test"], 600),
            first_data,
            second_data,
            step(&root, &npm, &["run", "build"], 600),
        ],
        outer_timeout: OUTER_MERIDIAN_TIMEOUT,
    })
}

fn trusted_executable(candidates: &[PathBuf], label: &str) -> Result<String, String> {
    #[cfg(unix)]
    use std::os::unix::fs::PermissionsExt;
    for candidate in candidates {
        let Ok(canonical) = candidate.canonicalize() else {
            continue;
        };
        let Ok(metadata) = fs::metadata(&canonical) else {
            continue;
        };
        #[cfg(unix)]
        let executable = metadata.permissions().mode() & 0o111 != 0;
        #[cfg(not(unix))]
        let executable = true;
        if metadata.is_file() && executable {
            return path_string(&canonical);
        }
    }
    Err(format!("trusted {label} executable is unavailable"))
}

fn step(cwd: &str, executable: &str, arguments: &[&str], timeout_seconds: u64) -> VerificationStep {
    let mut argv = vec![executable.to_string()];
    argv.extend(arguments.iter().map(|value| (*value).to_string()));
    VerificationStep {
        cwd: cwd.to_string(),
        argv,
        timeout_seconds,
        compare_stdout_group: None,
    }
}

struct VerificationRun {
    passed: bool,
    evidence: Vec<VerificationEvidence>,
}

struct VerificationSandbox {
    profile: String,
    scratch: PathBuf,
    meridian_database_url: Option<String>,
}

struct MeridianVerificationDatabase {
    url: String,
    port: u16,
}

fn run_verification(
    policy: &VerificationPolicy,
    sandbox: &VerificationSandbox,
) -> Result<VerificationRun, String> {
    let started = Instant::now();
    let mut evidence = Vec::new();
    let mut comparisons: HashMap<String, Vec<u8>> = HashMap::new();
    for step in &policy.steps {
        if started.elapsed() >= policy.outer_timeout {
            evidence.push(VerificationEvidence {
                argv: step.argv.clone(),
                cwd: step.cwd.clone(),
                exit_code: None,
                timed_out: true,
                stdout: String::new(),
                stderr: "verification policy exceeded its outer deadline".into(),
                output_truncated: false,
            });
            return Ok(VerificationRun {
                passed: false,
                evidence,
            });
        }
        let remaining = policy.outer_timeout.saturating_sub(started.elapsed());
        let timeout = Duration::from_secs(step.timeout_seconds).min(remaining);
        let sandbox_exec = "/usr/bin/sandbox-exec".to_string();
        if !Path::new(&sandbox_exec).is_file() {
            return Err("trusted macOS verification sandbox is unavailable".into());
        }
        let mut sandboxed_argv = vec![
            sandbox_exec,
            "-p".into(),
            sandbox.profile.clone(),
            "--".into(),
        ];
        sandboxed_argv.extend(step.argv.iter().cloned());
        let mut extra_environment = vec![
            ("TMPDIR", path_string(&sandbox.scratch)?),
            (
                "CARGO_TARGET_DIR",
                path_string(&sandbox.scratch.join("cargo-target"))?,
            ),
            (
                "npm_config_cache",
                path_string(&sandbox.scratch.join("npm-cache"))?,
            ),
            ("CARGO_NET_OFFLINE", "true".into()),
            ("npm_config_offline", "true".into()),
            ("npm_config_audit", "false".into()),
            ("npm_config_fund", "false".into()),
            ("npm_config_update_notifier", "false".into()),
            ("UV_OFFLINE", "1".into()),
            ("GIT_CONFIG_NOSYSTEM", "1".into()),
            ("GIT_CONFIG_GLOBAL", "/dev/null".into()),
        ];
        if policy.id == "meridian_v1" {
            // Prisma's generator maintains an engine checksum cache below
            // HOME. The exact verifier must never write the owner's cache, so
            // give Meridian a private HOME inside the disposable checkout.
            // npm, Prisma, tests, and Vite can then write only inside the same
            // sandbox whose tree is inspected and retired after verification.
            extra_environment.push(("HOME", path_string(&sandbox.scratch)?));
            // `npm ci --offline --ignore-scripts` deliberately skips Prisma's
            // postinstall downloader. Point generation at the integrity-checked
            // engines already installed from the lockfile so an empty private
            // HOME never turns exact verification into an implicit network
            // request for checksum metadata.
            let package_root = sandbox.scratch.parent().ok_or_else(|| {
                "Meridian verification scratch directory has no checkout parent".to_string()
            })?;
            let engines = package_root.join("node_modules/@prisma/engines");
            extra_environment.push((
                "PRISMA_SCHEMA_ENGINE_BINARY",
                path_string(&engines.join("schema-engine-darwin-arm64"))?,
            ));
            extra_environment.push((
                "PRISMA_QUERY_ENGINE_LIBRARY",
                path_string(&engines.join("libquery_engine-darwin-arm64.dylib.node"))?,
            ));
            if let Some(database_url) = &sandbox.meridian_database_url {
                // The value is loaded by the trusted host from Meridian's
                // private owner-only dotenv file. It is passed only through
                // the child environment, never argv, receipts, or evidence.
                extra_environment.push(("DATABASE_URL", database_url.clone()));
            }
        }
        let capture = run_command_owned_with_environment(
            &sandboxed_argv,
            Path::new(&step.cwd),
            timeout,
            MAX_COMMAND_CAPTURE_BYTES,
            None,
            &extra_environment,
        )?;
        let mut passed = capture.status.success()
            && !capture.timed_out
            && !capture.stdout_truncated
            && !capture.stderr_truncated;
        let mut comparison_error = None;
        if passed && let Some(group) = &step.compare_stdout_group {
            if let Some(previous) = comparisons.get(group) {
                if previous != &capture.stdout {
                    passed = false;
                    comparison_error = Some(format!(
                        "stdout did not byte-match the previous `{group}` verification"
                    ));
                }
            } else {
                comparisons.insert(group.clone(), capture.stdout.clone());
            }
        }
        let stderr = if let Some(error) = comparison_error {
            if capture.stderr.is_empty() {
                error
            } else {
                format!("{}\n{error}", String::from_utf8_lossy(&capture.stderr))
            }
        } else {
            String::from_utf8_lossy(&capture.stderr).into_owned()
        };
        let stdout = redact_evidence(&String::from_utf8_lossy(&capture.stdout));
        let stderr = redact_evidence(&stderr);
        let (stdout, stdout_evidence_truncated) = bounded_evidence_text(&stdout);
        let (stderr, stderr_evidence_truncated) = bounded_evidence_text(&stderr);
        evidence.push(VerificationEvidence {
            argv: step.argv.clone(),
            cwd: step.cwd.clone(),
            exit_code: capture.status.code(),
            timed_out: capture.timed_out,
            stdout,
            stderr,
            output_truncated: capture.stdout_truncated
                || capture.stderr_truncated
                || stdout_evidence_truncated
                || stderr_evidence_truncated,
        });
        if !passed {
            return Ok(VerificationRun {
                passed: false,
                evidence,
            });
        }
    }
    Ok(VerificationRun {
        passed: true,
        evidence,
    })
}

#[derive(Debug)]
struct DependencyLink {
    path: PathBuf,
    target: PathBuf,
}

#[derive(Debug)]
enum DependencyPreparation {
    NotNeeded,
    Prepared {
        installed_paths: Vec<PathBuf>,
        evidence: VerificationEvidence,
    },
    CandidateRejected(VerificationEvidence),
}

fn run_exact_verification(
    repository: &Path,
    common_git_dir: &Path,
    receipt: &ReconciliationReceipt,
    policy: &VerificationPolicy,
) -> Result<VerificationRun, String> {
    let dependency_install_required =
        exact_node_dependency_install_required(repository, &receipt.changed_paths, &policy.id);
    let integration_head = receipt.integration_head.as_deref().ok_or_else(|| {
        "exact verification was requested before integration target preparation".to_string()
    })?;
    let root = common_git_dir
        .join("eevee-deputy-reconciliation")
        .join("verification-worktrees");
    prepare_private_directory(
        root.parent()
            .ok_or_else(|| "verification root has no parent".to_string())?,
    )?;
    prepare_private_directory(&root)?;
    let checkout = PathBuf::from(&receipt.verification_worktree_path);
    if checkout.parent() != Some(root.as_path())
        || checkout
            != verification_checkout_path(
                common_git_dir,
                &receipt.task_id,
                receipt.attempt,
                &receipt.nonce,
            )
    {
        return Err("receipt verification checkout path is not the deterministic host path".into());
    }
    let checkout = match prepare_or_recover_verification_checkout(
        repository,
        &checkout,
        integration_head,
        &policy.id,
    )? {
        Ok(checkout) => checkout,
        Err(detail) => {
            return Ok(VerificationRun {
                passed: false,
                evidence: vec![host_verification_evidence(&checkout, detail)],
            });
        }
    };
    let scratch = checkout.join(".eevee-host-verification-tmp");
    prepare_private_directory(&scratch)?;

    let prepared =
        (|| -> Result<(VerificationPolicy, Vec<DependencyLink>, VerificationSandbox), String> {
            let links = if dependency_install_required {
                Vec::new()
            } else {
                link_verification_dependencies(repository, &checkout, &policy.id)?
            };
            let meridian_database = meridian_verification_database(repository, &policy.id)?;
            let policy = bind_verification_policy(policy, receipt)?;
            let policy = remap_verification_policy(&policy, repository, &checkout)?;
            let profile = verification_sandbox_profile(
                repository,
                common_git_dir,
                &checkout,
                &links,
                &policy,
                meridian_database.as_ref().map(|database| database.port),
            )?;
            Ok((
                policy,
                links,
                VerificationSandbox {
                    profile,
                    scratch: scratch.clone(),
                    meridian_database_url: meridian_database.map(|database| database.url),
                },
            ))
        })();
    let (remapped, links, sandbox) = match prepared {
        Ok(prepared) => prepared,
        Err(error) => {
            let recovery = recover_verification_artifacts(repository, &checkout, &policy.id);
            let cleanup = retire_verification_checkout(repository, &checkout);
            let mut detail = error;
            if let Err(recovery) = recovery {
                detail.push_str(&format!(
                    "; verification artifact recovery failed: {recovery}"
                ));
            }
            if let Err(cleanup) = cleanup {
                detail.push_str(&format!(
                    "; verification checkout cleanup failed: {cleanup}"
                ));
            }
            return Err(detail);
        }
    };

    let dependency_preparation = match prepare_exact_node_dependencies(
        &checkout,
        &receipt.changed_paths,
        &policy.id,
        dependency_install_required,
        &sandbox,
    ) {
        Ok(preparation) => preparation,
        Err(error) => {
            let cleanup =
                cleanup_exact_verification_artifacts(repository, &checkout, &policy.id, &links);
            return Err(match cleanup {
                Ok(()) => error,
                Err(cleanup) => format!("{error}; exact-checkout cleanup failed: {cleanup}"),
            });
        }
    };
    let mut installed_paths = Vec::new();
    let mut preparation_evidence = Vec::new();
    let candidate_rejected = match dependency_preparation {
        DependencyPreparation::NotNeeded => false,
        DependencyPreparation::Prepared {
            installed_paths: paths,
            evidence,
        } => {
            installed_paths = paths;
            preparation_evidence.push(evidence);
            false
        }
        DependencyPreparation::CandidateRejected(evidence) => {
            preparation_evidence.push(evidence);
            true
        }
    };

    let mut verification = if candidate_rejected {
        VerificationRun {
            passed: false,
            evidence: preparation_evidence,
        }
    } else {
        match run_verification(&remapped, &sandbox) {
            Ok(mut verification) => {
                preparation_evidence.append(&mut verification.evidence);
                verification.evidence = preparation_evidence;
                verification
            }
            Err(error) => VerificationRun {
                passed: false,
                evidence: vec![host_verification_evidence(
                    &checkout,
                    format!("verification runner failed: {error}"),
                )],
            },
        }
    };
    if let Err(error) = remove_verification_scratch(&checkout) {
        verification.passed = false;
        verification
            .evidence
            .push(host_verification_evidence(&checkout, error));
    }
    if let Err(error) = remove_dependency_links(&links, false) {
        verification.passed = false;
        verification
            .evidence
            .push(host_verification_evidence(&checkout, error));
    }
    if let Err(error) = remove_installed_node_dependencies(&installed_paths, false) {
        verification.passed = false;
        verification
            .evidence
            .push(host_verification_evidence(&checkout, error));
    }
    match exact_checkout_state(&checkout, integration_head) {
        Ok(()) => {}
        Err(error) => {
            verification.passed = false;
            verification
                .evidence
                .push(host_verification_evidence(&checkout, error));
        }
    }
    if let Err(error) = retire_verification_checkout(repository, &checkout) {
        verification.passed = false;
        verification.evidence.push(host_verification_evidence(
            &checkout,
            format!(
                "exact verification checkout was preserved because clean no-force retirement failed: {error}"
            ),
        ));
    }
    Ok(verification)
}

fn node_dependency_manifest_changed(changed_paths: &[String], policy_id: &str) -> bool {
    if !matches!(policy_id, "eevee_v1" | "meridian_v1") {
        return false;
    }
    changed_paths.iter().any(|path| {
        Path::new(path)
            .file_name()
            .and_then(OsStr::to_str)
            .is_some_and(|name| {
                matches!(
                    name,
                    "package.json"
                        | "package-lock.json"
                        | "npm-shrinkwrap.json"
                        | "pnpm-lock.yaml"
                        | "yarn.lock"
                )
            })
    })
}

fn exact_node_dependency_install_required(
    repository: &Path,
    changed_paths: &[String],
    policy_id: &str,
) -> bool {
    // Meridian's verifier runs Vite, Prisma generation, and the production
    // build. Those tools legitimately write generated or temporary files below
    // node_modules, so a read-only link to the owner's dependencies cannot be
    // an exact verification environment. Install the lockfile inside the
    // isolated checkout and keep every write inside its sandbox. EEVEE's UI
    // verifier retains the faster link path unless its manifests changed.
    (policy_id == "meridian_v1"
        && repository.file_name().and_then(OsStr::to_str) == Some("Meridian"))
        || node_dependency_manifest_changed(changed_paths, policy_id)
}

fn prepare_offline_meridian_prisma_engines(package_root: &Path) -> Result<(), String> {
    let cache_root = safe_home_directory()
        .map(|home| home.join(".cache/prisma/master"))
        .ok_or_else(|| "the host Prisma engine cache is unavailable".to_string())?;
    prepare_offline_meridian_prisma_engines_from_cache(package_root, &cache_root)
}

fn prepare_offline_meridian_prisma_engines_from_cache(
    package_root: &Path,
    cache_root: &Path,
) -> Result<(), String> {
    use sha2::{Digest, Sha256};

    let version_path = package_root.join("node_modules/@prisma/engines-version/package.json");
    require_no_symlink_components(package_root, &version_path)?;
    let version_bytes = fs::read(&version_path)
        .map_err(|error| format!("could not read the installed Prisma engine version: {error}"))?;
    let version_json = serde_json::from_slice::<serde_json::Value>(&version_bytes)
        .map_err(|error| format!("installed Prisma engine version is invalid JSON: {error}"))?;
    let engine_version = version_json
        .pointer("/prisma/enginesVersion")
        .and_then(serde_json::Value::as_str)
        .filter(|value| value.len() == 40 && value.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .ok_or_else(|| {
            "installed Prisma engine version is not a 40-character digest".to_string()
        })?;
    let source_root = cache_root.join(engine_version).join("darwin-arm64");
    let destination_root = package_root.join("node_modules/@prisma/engines");
    require_no_symlink_components(package_root, &destination_root)?;

    for (source_name, checksum_name, destination_name) in [
        (
            "schema-engine",
            "schema-engine.sha256",
            "schema-engine-darwin-arm64",
        ),
        (
            "libquery-engine",
            "libquery-engine.sha256",
            "libquery_engine-darwin-arm64.dylib.node",
        ),
    ] {
        let source = source_root.join(source_name);
        let checksum_path = source_root.join(checksum_name);
        let source_metadata = fs::symlink_metadata(&source).map_err(|error| {
            format!("cached Prisma engine `{source_name}` is unavailable: {error}")
        })?;
        if source_metadata.file_type().is_symlink()
            || !source_metadata.is_file()
            || source_metadata.len() > 128 * 1024 * 1024
        {
            return Err(format!(
                "cached Prisma engine `{source_name}` is not a bounded regular file"
            ));
        }
        let checksum_metadata = fs::symlink_metadata(&checksum_path).map_err(|error| {
            format!("cached Prisma checksum `{checksum_name}` is unavailable: {error}")
        })?;
        if checksum_metadata.file_type().is_symlink()
            || !checksum_metadata.is_file()
            || checksum_metadata.len() > 256
        {
            return Err(format!(
                "cached Prisma checksum `{checksum_name}` is not a bounded regular file"
            ));
        }
        let expected = fs::read_to_string(&checksum_path)
            .map_err(|error| format!("could not read `{checksum_name}`: {error}"))?;
        let expected = expected.trim();
        if expected.len() != 64 || !expected.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err(format!(
                "cached Prisma checksum `{checksum_name}` is invalid"
            ));
        }
        let mut input = File::open(&source)
            .map_err(|error| format!("could not open cached Prisma engine: {error}"))?;
        let mut digest = Sha256::new();
        let mut buffer = [0_u8; 64 * 1024];
        loop {
            let read = input
                .read(&mut buffer)
                .map_err(|error| format!("could not hash cached Prisma engine: {error}"))?;
            if read == 0 {
                break;
            }
            digest.update(&buffer[..read]);
        }
        let actual = format!("{:x}", digest.finalize());
        if !actual.eq_ignore_ascii_case(expected) {
            return Err(format!(
                "cached Prisma engine `{source_name}` failed its vendor checksum"
            ));
        }
        let destination = destination_root.join(destination_name);
        fs::copy(&source, &destination).map_err(|error| {
            format!("could not seed verified Prisma engine `{destination_name}`: {error}")
        })?;
        let destination_metadata = fs::symlink_metadata(&destination).map_err(|error| {
            format!("could not inspect seeded Prisma engine `{destination_name}`: {error}")
        })?;
        if destination_metadata.file_type().is_symlink() || !destination_metadata.is_file() {
            return Err(format!(
                "seeded Prisma engine `{destination_name}` is not a regular file"
            ));
        }
    }
    Ok(())
}

fn prepare_exact_node_dependencies(
    checkout: &Path,
    changed_paths: &[String],
    policy_id: &str,
    install_required: bool,
    sandbox: &VerificationSandbox,
) -> Result<DependencyPreparation, String> {
    if !install_required {
        return Ok(DependencyPreparation::NotNeeded);
    }
    let expected_root = match policy_id {
        "eevee_v1" => Path::new("apps/desktop/ui"),
        "meridian_v1" => Path::new(""),
        _ => return Ok(DependencyPreparation::NotNeeded),
    };
    let manifest_paths = changed_paths
        .iter()
        .filter(|path| {
            Path::new(path)
                .file_name()
                .and_then(OsStr::to_str)
                .is_some_and(|name| {
                    matches!(
                        name,
                        "package.json"
                            | "package-lock.json"
                            | "npm-shrinkwrap.json"
                            | "pnpm-lock.yaml"
                            | "yarn.lock"
                    )
                })
        })
        .collect::<Vec<_>>();
    if manifest_paths.iter().any(|path| {
        !Path::new(path)
            .parent()
            .unwrap_or_else(|| Path::new(""))
            .starts_with(expected_root)
    }) {
        return Ok(DependencyPreparation::CandidateRejected(
            host_verification_evidence(
                checkout,
                "candidate changed a Node dependency manifest outside the owner-selected verification package root"
                    .into(),
            ),
        ));
    }
    if manifest_paths.iter().any(|path| {
        Path::new(path)
            .file_name()
            .and_then(OsStr::to_str)
            .is_some_and(|name| matches!(name, "pnpm-lock.yaml" | "yarn.lock"))
    }) {
        return Ok(DependencyPreparation::CandidateRejected(
            host_verification_evidence(
                checkout,
                "candidate changed a non-npm lockfile, but this repository's host-selected verifier uses npm ci"
                    .into(),
            ),
        ));
    }

    let package_root = checkout.join(expected_root);
    let package_json = package_root.join("package.json");
    let lockfile = ["npm-shrinkwrap.json", "package-lock.json"]
        .into_iter()
        .map(|name| package_root.join(name))
        .find(|path| path.is_file());
    if !package_json.is_file() || lockfile.is_none() {
        return Ok(DependencyPreparation::CandidateRejected(
            host_verification_evidence(
                &package_root,
                "candidate dependency change omitted a regular package.json or npm lockfile required by deterministic npm ci"
                    .into(),
            ),
        ));
    }
    require_no_symlink_components(checkout, &package_json)?;
    require_no_symlink_components(checkout, lockfile.as_ref().unwrap())?;

    let installed_path = package_root.join("node_modules");
    remove_installed_node_dependencies(std::slice::from_ref(&installed_path), true)?;
    let npm = trusted_npm_executable()
        .map_err(|error| format!("dependency_preparation_retryable: {error}"))?;
    let cache = safe_home_directory()
        .map(|home| home.join(".npm"))
        .and_then(|path| path.canonicalize().ok())
        .ok_or_else(|| {
            "dependency_preparation_retryable: the host npm cache is unavailable".to_string()
        })?;
    let logs = sandbox.scratch.join("npm-logs");
    prepare_private_directory(&logs)?;
    let step = VerificationStep {
        cwd: path_string(&package_root)?,
        argv: vec![
            npm,
            "ci".into(),
            "--offline".into(),
            "--ignore-scripts".into(),
            "--audit=false".into(),
            "--fund=false".into(),
            "--no-progress".into(),
        ],
        timeout_seconds: 600,
        compare_stdout_group: None,
    };
    let mut sandboxed_argv = vec![
        "/usr/bin/sandbox-exec".into(),
        "-p".into(),
        sandbox.profile.clone(),
        "--".into(),
    ];
    sandboxed_argv.extend(step.argv.iter().cloned());
    let capture = run_command_owned_with_environment(
        &sandboxed_argv,
        &package_root,
        Duration::from_secs(step.timeout_seconds),
        MAX_COMMAND_CAPTURE_BYTES,
        None,
        &[
            ("TMPDIR", path_string(&sandbox.scratch)?),
            ("npm_config_cache", path_string(&cache)?),
            ("npm_config_logs_dir", path_string(&logs)?),
            ("npm_config_offline", "true".into()),
            ("npm_config_ignore_scripts", "true".into()),
            ("npm_config_audit", "false".into()),
            ("npm_config_fund", "false".into()),
            ("npm_config_update_notifier", "false".into()),
        ],
    )?;
    let stdout = redact_evidence(&String::from_utf8_lossy(&capture.stdout));
    let stderr = redact_evidence(&String::from_utf8_lossy(&capture.stderr));
    let (stdout, stdout_evidence_truncated) = bounded_evidence_text(&stdout);
    let (stderr, stderr_evidence_truncated) = bounded_evidence_text(&stderr);
    let evidence = VerificationEvidence {
        argv: step.argv,
        cwd: step.cwd,
        exit_code: capture.status.code(),
        timed_out: capture.timed_out,
        stdout,
        stderr,
        output_truncated: capture.stdout_truncated
            || capture.stderr_truncated
            || stdout_evidence_truncated
            || stderr_evidence_truncated,
    };
    if capture.status.success()
        && !capture.timed_out
        && !capture.stdout_truncated
        && !capture.stderr_truncated
    {
        if policy_id == "meridian_v1"
            && package_root
                .join("node_modules/@prisma/engines-version/package.json")
                .is_file()
            && let Err(error) = prepare_offline_meridian_prisma_engines(&package_root)
        {
            let cleanup =
                remove_installed_node_dependencies(std::slice::from_ref(&installed_path), true);
            return Err(match cleanup {
                Ok(()) => format!(
                    "dependency_preparation_retryable: could not prepare offline Prisma engines: {error}"
                ),
                Err(cleanup) => format!(
                    "dependency_preparation_retryable: could not prepare offline Prisma engines: {error}; partial dependency cleanup failed: {cleanup}"
                ),
            });
        }
        return Ok(DependencyPreparation::Prepared {
            installed_paths: vec![installed_path],
            evidence,
        });
    }

    let diagnostic = format!(
        "{}\n{}",
        String::from_utf8_lossy(&capture.stdout),
        String::from_utf8_lossy(&capture.stderr)
    )
    .to_ascii_lowercase();
    let cleanup = remove_installed_node_dependencies(std::slice::from_ref(&installed_path), true);
    if let Err(error) = cleanup {
        return Err(format!(
            "dependency_preparation_retryable: offline npm ci failed and partial dependency cleanup failed: {error}"
        ));
    }
    if capture.timed_out || capture.stdout_truncated || capture.stderr_truncated {
        return Err(
            "dependency_preparation_retryable: offline npm ci exceeded its host bound".into(),
        );
    }
    if contains_phrase(
        &diagnostic,
        &[
            "enotcached",
            "cache miss",
            "only-if-cached",
            "not in cache",
            "cache is unavailable",
        ],
    ) {
        return Err(
            "dependency_preparation_retryable: a lockfile artifact is absent from the host npm cache; the candidate remains on hold"
                .into(),
        );
    }
    if contains_phrase(
        &diagnostic,
        &[
            "eusage",
            "in sync",
            "ejsonparse",
            "invalid package",
            "invalid lockfile",
        ],
    ) {
        return Ok(DependencyPreparation::CandidateRejected(evidence));
    }
    let environment_detail = if !evidence.stderr.trim().is_empty() {
        evidence.stderr.trim()
    } else if !evidence.stdout.trim().is_empty() {
        evidence.stdout.trim()
    } else {
        "npm returned no diagnostic output"
    };
    Err(format!(
        "dependency_preparation_retryable: host-controlled offline npm ci failed for an environmental reason: {environment_detail}"
    ))
}

fn trusted_npm_executable() -> Result<String, String> {
    let mut candidates = vec![
        PathBuf::from("/opt/homebrew/bin/npm"),
        PathBuf::from("/usr/local/bin/npm"),
    ];
    if let Some(home) = safe_home_directory() {
        candidates.push(home.join(".local/bin/npm"));
        candidates.push(home.join(".hermes/node/bin/npm"));
    }
    trusted_executable(&candidates, "npm")
}

fn contains_phrase(text: &str, phrases: &[&str]) -> bool {
    phrases.iter().any(|phrase| text.contains(phrase))
}

fn prepare_or_recover_verification_checkout(
    repository: &Path,
    checkout: &Path,
    expected_head: &str,
    policy_id: &str,
) -> Result<Result<PathBuf, String>, String> {
    let worktrees = list_worktrees(repository)?;
    let listed = worktrees
        .iter()
        .filter(|worktree| worktree.path == checkout)
        .collect::<Vec<_>>();
    if listed.len() > 1 {
        return Err("Git listed the deterministic verification checkout more than once".into());
    }
    match fs::symlink_metadata(checkout) {
        Ok(metadata) => {
            if metadata.file_type().is_symlink() || !metadata.file_type().is_dir() {
                return Err("deterministic verification checkout is not a real directory".into());
            }
            if listed.len() != 1 {
                return Err(
                    "deterministic verification path exists without its registered Git worktree"
                        .into(),
                );
            }
            let checkout = canonical_directory(checkout, "recovered verification checkout")?;
            if let Err(error) = recover_verification_artifacts(repository, &checkout, policy_id) {
                return Ok(Err(error));
            }
            let current = current_owner_state(&checkout)?;
            let clean = worktree_has_no_tracked_or_untracked_changes(&checkout)?;
            if current.reference.is_none() && current.head == expected_head && clean {
                prepare_private_directory(&checkout)?;
                return Ok(Ok(checkout));
            }
            if !clean {
                return Ok(Err(
                    "recovered exact verification checkout contains tracked or non-ignored untracked changes and was preserved"
                        .into(),
                ));
            }
            retire_verification_checkout(repository, &checkout)?;
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            if !listed.is_empty() {
                // A crash can remove the directory after Git registered it.
                // Targeted no-force removal retires only this host-derived path.
                retire_verification_checkout(repository, checkout)?;
            }
        }
        Err(error) => {
            return Err(format!(
                "could not inspect deterministic verification checkout: {error}"
            ));
        }
    }
    let added = git_capture_owned(
        repository,
        &[
            "worktree".into(),
            "add".into(),
            "--detach".into(),
            path_string(checkout)?,
            expected_head.into(),
        ],
        GIT_TIMEOUT,
        MAX_GIT_CAPTURE_BYTES,
        None,
    )?;
    require_success(&added, "exact verification worktree creation")?;
    prepare_private_directory(checkout)?;
    Ok(Ok(canonical_directory(
        checkout,
        "exact verification checkout",
    )?))
}

fn recover_verification_artifacts(
    repository: &Path,
    checkout: &Path,
    policy_id: &str,
) -> Result<(), String> {
    let links = expected_dependency_links(repository, checkout, policy_id)?;
    let mut failures = Vec::new();
    let installed_paths = expected_node_dependency_paths(checkout, policy_id);
    if let Err(error) = remove_installed_node_dependencies(&installed_paths, true) {
        failures.push(error);
    }
    if let Err(error) = remove_dependency_links(&links, true) {
        failures.push(error);
    }
    if let Err(error) = remove_verification_scratch(checkout) {
        failures.push(error);
    }
    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures.join("; "))
    }
}

fn cleanup_exact_verification_artifacts(
    repository: &Path,
    checkout: &Path,
    policy_id: &str,
    links: &[DependencyLink],
) -> Result<(), String> {
    let mut failures = Vec::new();
    if let Err(error) = remove_verification_scratch(checkout) {
        failures.push(error);
    }
    if let Err(error) = remove_dependency_links(links, true) {
        failures.push(error);
    }
    if let Err(error) = remove_installed_node_dependencies(
        &expected_node_dependency_paths(checkout, policy_id),
        true,
    ) {
        failures.push(error);
    }
    if let Err(error) = retire_verification_checkout(repository, checkout) {
        failures.push(error);
    }
    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures.join("; "))
    }
}

fn expected_node_dependency_paths(checkout: &Path, policy_id: &str) -> Vec<PathBuf> {
    match policy_id {
        "eevee_v1" => vec![checkout.join("apps/desktop/ui/node_modules")],
        "meridian_v1" => vec![checkout.join("node_modules")],
        _ => Vec::new(),
    }
}

fn remap_verification_policy(
    policy: &VerificationPolicy,
    repository: &Path,
    checkout: &Path,
) -> Result<VerificationPolicy, String> {
    let mut remapped = policy.clone();
    for step in &mut remapped.steps {
        let relative = Path::new(&step.cwd)
            .strip_prefix(repository)
            .map_err(|_| "verification working directory escaped the selected repository")?;
        let cwd = checkout.join(relative);
        step.cwd = path_string(&canonical_directory(
            &cwd,
            "exact verification working directory",
        )?)?;
        for argument in &mut step.argv {
            let original = Path::new(argument);
            if !original.is_absolute() {
                continue;
            }
            let Ok(relative) = original.strip_prefix(repository) else {
                continue;
            };
            let mapped = checkout.join(relative);
            let dependency_path = relative.starts_with("node_modules")
                || relative.starts_with("apps/desktop/ui/node_modules");
            if !dependency_path {
                require_no_symlink_components(checkout, &mapped).map_err(|error| {
                    format!(
                        "verification argument `{}` is not exact-checkout-owned: {error}",
                        original.display()
                    )
                })?;
            }
            argument.clone_from(&path_string(&mapped)?);
        }
    }
    Ok(remapped)
}

fn bind_verification_policy(
    policy: &VerificationPolicy,
    receipt: &ReconciliationReceipt,
) -> Result<VerificationPolicy, String> {
    let mut bound = policy.clone();
    if bound.id != LOCAL_REPOSITORY_POLICY_ID {
        return Ok(bound);
    }
    validate_object_id(&receipt.base_head)?;
    let range = format!("{}..HEAD", receipt.base_head);
    let mut replacements = 0usize;
    for step in &mut bound.steps {
        for argument in &mut step.argv {
            if argument == LOCAL_REPOSITORY_BASE_RANGE_ARG {
                argument.clone_from(&range);
                replacements += 1;
            }
        }
    }
    if replacements != 1 {
        return Err(
            "local repository verification policy omitted its exact launch-base binding".into(),
        );
    }
    Ok(bound)
}

fn link_verification_dependencies(
    repository: &Path,
    checkout: &Path,
    policy_id: &str,
) -> Result<Vec<DependencyLink>, String> {
    let links = expected_dependency_links(repository, checkout, policy_id)?;
    for link in &links {
        let relative = link
            .path
            .strip_prefix(checkout)
            .map_err(|_| "verification dependency destination escaped its checkout")?;
        let relative = path_string(relative)?;
        if fs::symlink_metadata(&link.path).is_ok() {
            return Err(format!(
                "verification dependency destination `{relative}` already exists"
            ));
        }
        // The destination does not exist yet, so a directory-only ignore rule
        // such as `node_modules/` is only matched when Git is asked about a
        // directory-shaped path.
        let ignored_probe = format!("{relative}/");
        let ignored = git_capture(
            checkout,
            &[
                "check-ignore",
                "--quiet",
                "--no-index",
                "--",
                &ignored_probe,
            ],
            GIT_TIMEOUT,
            4096,
        )?;
        if !ignored.status.success() {
            return Err(format!(
                "verification dependency destination `{relative}` is not ignored by the exact commit"
            ));
        }
        let parent = link
            .path
            .parent()
            .ok_or_else(|| "verification dependency has no parent".to_string())?;
        canonical_directory(parent, "verification dependency parent")?;
        #[cfg(unix)]
        std::os::unix::fs::symlink(&link.target, &link.path).map_err(|error| {
            format!("could not link verification dependency `{relative}`: {error}")
        })?;
        #[cfg(not(unix))]
        return Err("verification dependency links are unavailable on this platform".into());
    }
    Ok(links)
}

fn expected_dependency_links(
    repository: &Path,
    checkout: &Path,
    policy_id: &str,
) -> Result<Vec<DependencyLink>, String> {
    let paths: &[&str] = match policy_id {
        "eevee_v1" => &["apps/desktop/ui/node_modules"],
        "meridian_v1" => &["node_modules"],
        _ => &[],
    };
    let mut links = Vec::new();
    for relative in paths {
        let source = repository.join(relative);
        let metadata = match fs::symlink_metadata(&source) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => {
                return Err(format!(
                    "could not inspect verification dependency `{relative}`: {error}"
                ));
            }
        };
        if metadata.file_type().is_symlink() || !metadata.file_type().is_dir() {
            return Err(format!(
                "verification dependency `{relative}` is not a real directory"
            ));
        }
        let source = canonical_directory(&source, "verification dependency")?;
        links.push(DependencyLink {
            path: checkout.join(relative),
            target: source,
        });
    }
    Ok(links)
}

fn meridian_verification_database(
    repository: &Path,
    policy_id: &str,
) -> Result<Option<MeridianVerificationDatabase>, String> {
    #[cfg(unix)]
    use std::os::unix::fs::PermissionsExt;

    if policy_id != "meridian_v1"
        || repository.file_name().and_then(OsStr::to_str) != Some("Meridian")
    {
        return Ok(None);
    }
    let dotenv_path = repository.join(".env");
    let metadata = fs::symlink_metadata(&dotenv_path)
        .map_err(|_| "Meridian exact verification requires its private .env file".to_string())?;
    if metadata.file_type().is_symlink() || !metadata.file_type().is_file() {
        return Err("Meridian .env must be a regular non-symlink file".into());
    }
    if metadata.len() > 16 * 1024 {
        return Err("Meridian .env exceeds the bounded verifier input size".into());
    }
    #[cfg(unix)]
    if metadata.permissions().mode() & 0o077 != 0 {
        return Err("Meridian .env must not be readable by group or other users".into());
    }

    let entries = dotenvy::from_path_iter(&dotenv_path)
        .map_err(|_| "Meridian .env could not be parsed by the trusted host".to_string())?;
    let mut database_url = None;
    for entry in entries {
        let (key, value) =
            entry.map_err(|_| "Meridian .env contains an invalid entry".to_string())?;
        if key != "DATABASE_URL" {
            continue;
        }
        if database_url.replace(value).is_some() {
            return Err("Meridian .env defines DATABASE_URL more than once".into());
        }
    }
    let database_url = database_url
        .filter(|value| !value.is_empty() && value.len() <= 4_096)
        .ok_or_else(|| "Meridian .env has no bounded DATABASE_URL".to_string())?;
    let parsed = url::Url::parse(&database_url)
        .map_err(|_| "Meridian DATABASE_URL is not a valid URL".to_string())?;
    if !matches!(parsed.scheme(), "postgres" | "postgresql") {
        return Err("Meridian DATABASE_URL must use PostgreSQL".into());
    }
    let loopback = match parsed.host() {
        Some(url::Host::Domain(host)) => {
            host.eq_ignore_ascii_case("localhost")
                || host
                    .parse::<std::net::IpAddr>()
                    .is_ok_and(|address| address.is_loopback())
        }
        Some(url::Host::Ipv4(host)) => host.is_loopback(),
        Some(url::Host::Ipv6(host)) => host.is_loopback(),
        None => false,
    };
    if !loopback {
        return Err("Meridian exact verification refuses a non-loopback database endpoint".into());
    }
    let port = parsed.port().unwrap_or(5432);
    Ok(Some(MeridianVerificationDatabase {
        url: database_url,
        port,
    }))
}

fn verification_sandbox_profile(
    repository: &Path,
    common_git_dir: &Path,
    checkout: &Path,
    links: &[DependencyLink],
    policy: &VerificationPolicy,
    loopback_database_port: Option<u16>,
) -> Result<String, String> {
    let home = safe_home_directory()
        .and_then(|path| path.canonicalize().ok())
        .ok_or_else(|| {
            "verification sandbox cannot resolve the user's home directory".to_string()
        })?;
    verification_sandbox_profile_with_home(
        repository,
        common_git_dir,
        checkout,
        links,
        policy,
        &home,
        loopback_database_port,
    )
}

fn verification_sandbox_profile_with_home(
    repository: &Path,
    common_git_dir: &Path,
    checkout: &Path,
    links: &[DependencyLink],
    policy: &VerificationPolicy,
    home: &Path,
    loopback_database_port: Option<u16>,
) -> Result<String, String> {
    let mut readable = vec![checkout.to_path_buf(), common_git_dir.to_path_buf()];
    readable.extend(links.iter().map(|link| link.target.clone()));
    for relative in [
        ".cargo/bin",
        ".cargo/registry",
        ".cargo/git",
        ".cargo/config",
        ".cargo/config.toml",
        ".rustup",
        ".hermes/node",
        ".local/bin",
        ".npm",
        "Library/Caches/uv",
    ] {
        let path = home.join(relative);
        if fs::symlink_metadata(&path).is_ok() {
            readable.push(path.canonicalize().map_err(|error| {
                format!("could not resolve verification runtime dependency: {error}")
            })?);
        }
    }
    readable.sort();
    readable.dedup();

    // Seatbelt denials override later allows. Express the exceptions inside
    // each denial filter instead of relying on an ineffective deny-then-allow
    // sequence. Candidate processes can write only within the deterministic
    // exact checkout. Under HOME and the owner repository they can read only
    // exact code, Git metadata, toolchains/caches, and explicit dependency
    // targets (which remain non-writable through the global write filter).
    // `/dev/null` is the only non-checkout write exception: trusted Git opens
    // it while suppressing hooks/config helpers, and it cannot retain data.
    let network_rule = if let Some(port) = loopback_database_port {
        format!("(deny network* (require-not (remote tcp \"localhost:{port}\")))\n")
    } else {
        "(deny network*)\n".into()
    };
    let mut profile = format!(
        "(version 1)\n(allow default)\n{network_rule}(deny process-exec (literal \"/usr/bin/security\"))\n(deny mach-lookup (global-name \"com.apple.SecurityServer\"))\n(deny mach-lookup (global-name \"com.apple.securityd\"))\n(deny mach-lookup (global-name \"com.apple.securityd.xpc\"))\n(deny mach-lookup (global-name \"com.apple.securityd.system\"))\n(deny mach-lookup (global-name-regex #\"^com\\\\.apple\\\\.securityd(?:\\\\.|$)\"))\n(deny mach-lookup (global-name-regex #\"^com\\\\.apple\\\\.(?:secd|akd|accountsd|authd)(?:\\\\.|$)\"))\n(deny mach-lookup (global-name-regex #\"^com\\\\.apple\\\\.(?:SecurityAgent|security\\\\.agent|LocalAuthentication\\\\.UIAgent)(?:\\\\.|$)\"))\n(deny file-write* (require-all (require-not (subpath \"{}\")) (require-not (literal \"/dev/null\"))))\n",
        sandbox_quote_path(checkout)?,
    );
    append_process_exec_restriction(&mut profile, checkout, links, policy, home)?;
    append_filtered_read_denial(&mut profile, home, &readable)?;
    append_filtered_read_denial(&mut profile, repository, &readable)?;
    Ok(profile)
}

fn append_process_exec_restriction(
    profile: &mut String,
    checkout: &Path,
    links: &[DependencyLink],
    policy: &VerificationPolicy,
    home: &Path,
) -> Result<(), String> {
    let mut literals = BTreeSet::new();
    let mut subpaths = BTreeSet::new();
    subpaths.insert(checkout.to_path_buf());
    subpaths.extend(links.iter().map(|link| link.target.clone()));
    for relative in [
        ".cargo/bin",
        ".rustup/toolchains",
        ".hermes/node",
        "Library/Caches/uv",
    ] {
        let path = home.join(relative);
        if let Ok(canonical) = path.canonicalize() {
            subpaths.insert(canonical);
        }
    }
    for step in &policy.steps {
        let executable = PathBuf::from(
            step.argv
                .first()
                .ok_or_else(|| "verification step omitted its executable".to_string())?,
        );
        if !executable.is_absolute() {
            return Err("verification executable is not an absolute host-selected path".into());
        }
        literals.insert(executable.clone());
        if let Ok(canonical) = executable.canonicalize() {
            literals.insert(canonical);
        }
    }
    // Fixed host toolchain dependencies used by Cargo, npm, uv, and the
    // owner-selected shell verification scripts. Keeping `/usr/bin` as a
    // directory allowance would silently re-enable `/usr/bin/security` and
    // every future system broker CLI, so system tools are literals.
    for executable in [
        "/bin/bash",
        "/bin/cat",
        "/bin/chmod",
        "/bin/cp",
        "/bin/date",
        "/bin/echo",
        "/bin/kill",
        "/bin/ln",
        "/bin/ls",
        "/bin/mkdir",
        "/bin/mv",
        "/bin/pwd",
        "/bin/rm",
        "/bin/sh",
        "/bin/sleep",
        "/bin/test",
        "/usr/bin/arch",
        "/usr/bin/awk",
        "/usr/bin/basename",
        "/usr/bin/codesign",
        "/usr/bin/cut",
        "/usr/bin/defaults",
        "/usr/bin/dirname",
        "/usr/bin/env",
        "/usr/bin/find",
        "/usr/bin/git",
        "/usr/bin/grep",
        "/usr/bin/head",
        "/usr/bin/id",
        "/usr/bin/ld",
        "/usr/bin/make",
        "/usr/bin/mktemp",
        "/usr/bin/otool",
        "/usr/bin/plutil",
        "/usr/bin/printf",
        "/usr/bin/python3",
        "/usr/bin/sed",
        "/usr/bin/sort",
        "/usr/bin/stat",
        "/usr/bin/swiftc",
        "/usr/bin/tail",
        "/usr/bin/tee",
        "/usr/bin/touch",
        "/usr/bin/tr",
        "/usr/bin/true",
        "/usr/bin/uname",
        "/usr/bin/uniq",
        "/usr/bin/wc",
        "/usr/bin/xargs",
        "/usr/bin/xcrun",
        "/usr/bin/xcodebuild",
        "/opt/homebrew/bin/node",
        "/usr/local/bin/node",
    ] {
        let path = PathBuf::from(executable);
        if path.is_file() {
            literals.insert(path);
        }
    }
    // Dependency preparation runs the host-selected npm CLI before the
    // policy's own steps. Homebrew resolves `/opt/homebrew/bin/npm` to a JS
    // entrypoint under `/opt/homebrew/lib/node_modules`, so it must be named
    // explicitly rather than relying on the Node binary's Cellar allowance.
    if let Ok(npm) = trusted_npm_executable() {
        literals.insert(PathBuf::from(npm));
    }
    for directory in [
        "/Library/Developer/CommandLineTools/usr/bin",
        "/Applications/Xcode.app/Contents/Developer/usr/bin",
        "/Applications/Xcode.app/Contents/Developer/Toolchains",
        "/Applications/Xcode.app/Contents/Developer/Library/Frameworks/Python3.framework",
        "/opt/homebrew/Cellar",
        "/opt/homebrew/opt",
    ] {
        let path = PathBuf::from(directory);
        if let Ok(canonical) = path.canonicalize() {
            subpaths.insert(canonical);
        }
    }

    profile.push_str("(deny process-exec (require-not (require-any");
    for path in literals {
        profile.push_str(&format!(" (literal \"{}\")", sandbox_quote_path(&path)?));
    }
    for path in subpaths {
        profile.push_str(&format!(" (subpath \"{}\")", sandbox_quote_path(&path)?));
    }
    profile.push_str(")))\n");
    Ok(())
}

fn append_filtered_read_denial(
    profile: &mut String,
    denied_root: &Path,
    readable: &[PathBuf],
) -> Result<(), String> {
    profile.push_str(&format!(
        "(deny file-read* (require-all (subpath \"{}\")",
        sandbox_quote_path(denied_root)?,
    ));
    let mut traversal_directories = BTreeSet::new();
    traversal_directories.insert(denied_root.to_path_buf());
    for path in readable.iter().filter(|path| path.starts_with(denied_root)) {
        profile.push_str(&format!(
            " (require-not (subpath \"{}\"))",
            sandbox_quote_path(path)?,
        ));
        let mut ancestor = path.parent();
        while let Some(directory) = ancestor {
            if !directory.starts_with(denied_root) {
                break;
            }
            traversal_directories.insert(directory.to_path_buf());
            if directory == denied_root {
                break;
            }
            ancestor = directory.parent();
        }
    }
    for directory in traversal_directories {
        profile.push_str(&format!(
            " (require-not (literal \"{}\"))",
            sandbox_quote_path(&directory)?
        ));
    }
    profile.push_str("))\n");
    Ok(())
}

fn sandbox_quote_path(path: &Path) -> Result<String, String> {
    let value = path_string(path)?;
    if value.contains(['\n', '\r', '\0']) {
        return Err("verification sandbox path contains a control character".into());
    }
    Ok(value.replace('\\', "\\\\").replace('"', "\\\""))
}

fn worktree_has_no_tracked_or_untracked_changes(checkout: &Path) -> Result<bool, String> {
    let status = git_capture(
        checkout,
        &["status", "--porcelain=v2", "-z", "--untracked-files=all"],
        GIT_TIMEOUT,
        MAX_GIT_CAPTURE_BYTES,
    )?;
    require_success(&status, "exact verification checkout status")?;
    Ok(!status.stdout_truncated && status.stdout.is_empty())
}

fn remove_verification_scratch(checkout: &Path) -> Result<(), String> {
    let scratch = checkout.join(".eevee-host-verification-tmp");
    let metadata = match fs::symlink_metadata(&scratch) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => {
            return Err(format!(
                "could not inspect verification scratch directory: {error}"
            ));
        }
    };
    if metadata.file_type().is_symlink() {
        fs::remove_file(&scratch)
            .map_err(|error| format!("could not remove verification scratch symlink: {error}"))
    } else if metadata.file_type().is_dir() {
        fs::remove_dir_all(&scratch)
            .map_err(|error| format!("could not remove verification scratch directory: {error}"))
    } else {
        Err("verification scratch path changed to a non-directory and was preserved".into())
    }
}

fn exact_checkout_state(checkout: &Path, worker_head: &str) -> Result<(), String> {
    let state = current_owner_state(checkout)?;
    if state.reference.is_some() || state.head != worker_head {
        return Err(format!(
            "verification did not remain detached at exact worker HEAD {worker_head}; found {:?} at {}",
            state.reference, state.head
        ));
    }
    if !worktree_has_no_tracked_or_untracked_changes(checkout)? {
        return Err(
            "verification modified tracked files or left non-ignored untracked output in its exact checkout"
                .into(),
        );
    }
    Ok(())
}

fn remove_dependency_links(links: &[DependencyLink], missing_is_ok: bool) -> Result<(), String> {
    let mut failures = Vec::new();
    for link in links.iter().rev() {
        let metadata = match fs::symlink_metadata(&link.path) {
            Ok(metadata) => metadata,
            Err(error) if missing_is_ok && error.kind() == std::io::ErrorKind::NotFound => {
                continue;
            }
            Err(error) => {
                failures.push(format!(
                    "verification dependency link `{}` disappeared: {error}",
                    link.path.display()
                ));
                continue;
            }
        };
        if !metadata.file_type().is_symlink()
            || fs::read_link(&link.path).ok().as_deref() != Some(link.target.as_path())
        {
            failures.push(format!(
                "verification dependency link `{}` changed during verification",
                link.path.display()
            ));
            continue;
        }
        if let Err(error) = fs::remove_file(&link.path) {
            failures.push(format!(
                "could not remove verification dependency link `{}`: {error}",
                link.path.display()
            ));
        }
    }
    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures.join("; "))
    }
}

fn remove_installed_node_dependencies(
    paths: &[PathBuf],
    missing_is_ok: bool,
) -> Result<(), String> {
    let mut failures = Vec::new();
    for path in paths.iter().rev() {
        if path.file_name().and_then(OsStr::to_str) != Some("node_modules") {
            failures.push("host dependency cleanup received a non-node_modules path".into());
            continue;
        }
        let metadata = match fs::symlink_metadata(path) {
            Ok(metadata) => metadata,
            Err(error) if missing_is_ok && error.kind() == std::io::ErrorKind::NotFound => {
                continue;
            }
            Err(error) => {
                failures.push(format!(
                    "verification dependency directory `{}` disappeared: {error}",
                    path.display()
                ));
                continue;
            }
        };
        if metadata.file_type().is_symlink() {
            // Owner dependency links have a separate exact-target validator.
            continue;
        }
        if !metadata.file_type().is_dir() {
            failures.push(format!(
                "verification dependency path `{}` became a non-directory and was preserved",
                path.display()
            ));
            continue;
        }
        if let Err(error) = fs::remove_dir_all(path) {
            failures.push(format!(
                "could not remove host-installed verification dependencies `{}`: {error}",
                path.display()
            ));
        }
    }
    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures.join("; "))
    }
}

fn retire_verification_checkout(repository: &Path, checkout: &Path) -> Result<(), String> {
    let removed = git_capture_owned(
        repository,
        &["worktree".into(), "remove".into(), path_string(checkout)?],
        GIT_TIMEOUT,
        MAX_GIT_CAPTURE_BYTES,
        None,
    )?;
    require_success(&removed, "exact verification worktree no-force removal")
}

fn host_verification_evidence(cwd: &Path, detail: String) -> VerificationEvidence {
    let detail = redact_evidence(&detail);
    let (stderr, output_truncated) = bounded_evidence_text(&detail);
    VerificationEvidence {
        argv: vec!["eevee-host-exact-checkout-proof".into()],
        cwd: cwd.display().to_string(),
        exit_code: None,
        timed_out: false,
        stdout: String::new(),
        stderr,
        output_truncated,
    }
}

fn bounded_evidence_text(value: &str) -> (String, bool) {
    let count = value.chars().count();
    if count <= MAX_EVIDENCE_STREAM_CHARS {
        return (value.to_string(), false);
    }
    let marker = "\n...[evidence truncated by Eevee]...\n";
    let kept = MAX_EVIDENCE_STREAM_CHARS.saturating_sub(marker.chars().count());
    let head = kept / 2;
    let tail = kept.saturating_sub(head);
    let beginning = value.chars().take(head).collect::<String>();
    let ending = value
        .chars()
        .rev()
        .take(tail)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect::<String>();
    (format!("{beginning}{marker}{ending}"), true)
}

fn redact_evidence(value: &str) -> String {
    let mut redacted = value.to_string();
    for (key, secret) in std::env::vars() {
        let key = key.to_ascii_uppercase();
        let sensitive = [
            "TOKEN",
            "SECRET",
            "PASSWORD",
            "CREDENTIAL",
            "API_KEY",
            "AUTH",
        ]
        .iter()
        .any(|needle| key.contains(needle));
        if sensitive && secret.len() >= 4 && redacted.contains(&secret) {
            redacted = redacted.replace(&secret, "[REDACTED]");
        }
    }
    redacted
}

fn receipt_path(
    common_git_dir: &Path,
    task_id: &str,
    attempt: u32,
    nonce: &str,
) -> Result<PathBuf, String> {
    use sha2::{Digest, Sha256};
    let root = common_git_dir.join("eevee-deputy-reconciliation");
    let receipts = root.join("receipts");
    prepare_private_directory(&root)?;
    prepare_private_directory(&receipts)?;
    let digest = Sha256::digest(format!("{task_id}\0{attempt}\0{nonce}").as_bytes());
    Ok(receipts.join(format!("receipt-{digest:x}.json")))
}

fn verification_checkout_path(
    common_git_dir: &Path,
    task_id: &str,
    attempt: u32,
    nonce: &str,
) -> PathBuf {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(format!("{task_id}\0{attempt}\0{nonce}").as_bytes());
    common_git_dir
        .join("eevee-deputy-reconciliation")
        .join("verification-worktrees")
        .join(format!("verify-{digest:x}"))
}

fn prepare_private_directory(path: &Path) -> Result<(), String> {
    match fs::symlink_metadata(path) {
        Ok(metadata) => {
            if metadata.file_type().is_symlink() || !metadata.file_type().is_dir() {
                return Err("reconciliation evidence directory is not a real directory".into());
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            fs::create_dir(path).map_err(|error| {
                format!("could not create reconciliation evidence directory: {error}")
            })?;
        }
        Err(error) => {
            return Err(format!(
                "could not inspect reconciliation evidence directory: {error}"
            ));
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o700)).map_err(|error| {
            format!("could not restrict reconciliation evidence directory: {error}")
        })?;
    }
    Ok(())
}

fn load_receipt(path: &Path) -> Result<ReconciliationReceipt, String> {
    require_private_regular_file(path, 4 * 1024 * 1024, "reconciliation receipt")?;
    let bytes = fs::read(path)
        .map_err(|error| format!("could not read reconciliation receipt: {error}"))?;
    let receipt: ReconciliationReceipt = serde_json::from_slice(&bytes)
        .map_err(|error| format!("reconciliation receipt is malformed: {error}"))?;
    if receipt.schema_version != RECEIPT_SCHEMA_VERSION {
        return Err("reconciliation receipt schema is unsupported".into());
    }
    Ok(receipt)
}

fn write_receipt_atomic(
    path: &Path,
    receipt: &ReconciliationReceipt,
    create: bool,
) -> Result<(), String> {
    #[cfg(test)]
    if receipt.state == ReceiptState::VerificationPassed {
        let mut target = FAIL_TERMINAL_RECEIPT_AT_PATH
            .lock()
            .map_err(|_| "receipt failure injection lock poisoned".to_string())?;
        if target.as_deref() == Some(path) {
            *target = None;
            return Err("injected post-integration receipt persistence failure".into());
        }
    }
    let directory = path
        .parent()
        .ok_or_else(|| "reconciliation receipt has no parent directory".to_string())?;
    require_private_directory(directory, "reconciliation receipt directory")?;
    if create && path.exists() {
        return Err("reconciliation receipt already exists".into());
    }
    if !create && !path.exists() {
        return Err("reconciliation receipt disappeared before its update".into());
    }
    if path.exists() {
        require_private_regular_file(path, 4 * 1024 * 1024, "reconciliation receipt")?;
    }
    let payload = serde_json::to_vec_pretty(receipt)
        .map_err(|error| format!("could not encode reconciliation receipt: {error}"))?;
    if payload.len() > 4 * 1024 * 1024 {
        return Err("reconciliation receipt exceeds its byte bound".into());
    }
    let sequence = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let temporary = directory.join(format!(".receipt-{}-{sequence}.tmp", std::process::id()));
    let result = (|| -> Result<(), String> {
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options
                .mode(0o600)
                .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC);
        }
        let mut file = options
            .open(&temporary)
            .map_err(|error| format!("could not create reconciliation receipt: {error}"))?;
        file.write_all(&payload)
            .and_then(|_| file.write_all(b"\n"))
            .and_then(|_| file.sync_all())
            .map_err(|error| format!("could not sync reconciliation receipt: {error}"))?;
        fs::rename(&temporary, path)
            .map_err(|error| format!("could not publish reconciliation receipt: {error}"))?;
        File::open(directory)
            .and_then(|directory| directory.sync_all())
            .map_err(|error| format!("could not sync reconciliation receipt directory: {error}"))?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

fn validate_receipt_identity(
    receipt: &ReconciliationReceipt,
    request: &ReconciliationRequest<'_>,
    repository: &Path,
    candidate: &DerivedCandidate,
    policy: &VerificationPolicy,
) -> Result<(), String> {
    validate_receipt_base_identity(receipt, request, repository, policy)?;
    if receipt.owner_ref != candidate.owner_ref
        || receipt.base_head != candidate.base_head
        || receipt.worker_ref != candidate.worker_ref
        || receipt.worker_head != candidate.worker_head
        || receipt.worktree_path != path_string(&candidate.worktree_path)?
        || receipt.policy_id != policy.id
        || receipt.verification_steps != policy.steps
    {
        return Err("reconciliation receipt identity or owner-controlled policy changed".into());
    }
    Ok(())
}

fn validate_receipt_base_identity(
    receipt: &ReconciliationReceipt,
    request: &ReconciliationRequest<'_>,
    repository: &Path,
    policy: &VerificationPolicy,
) -> Result<(), String> {
    validate_receipt_static_identity(receipt, request, repository)?;
    if receipt.policy_id != policy.id || receipt.verification_steps != policy.steps {
        return Err("reconciliation receipt identity or owner-controlled policy changed".into());
    }
    Ok(())
}

fn validate_receipt_static_identity(
    receipt: &ReconciliationReceipt,
    request: &ReconciliationRequest<'_>,
    repository: &Path,
) -> Result<(), String> {
    if receipt.task_id != request.task_id
        || receipt.attempt != request.handoff.attempt
        || receipt.nonce != request.handoff.nonce
        || receipt.repository != path_string(repository)?
    {
        return Err("reconciliation receipt immutable identity is invalid".into());
    }
    validate_receipt_shape(receipt)
}

fn validate_receipt_shape(receipt: &ReconciliationReceipt) -> Result<(), String> {
    if receipt.schema_version != RECEIPT_SCHEMA_VERSION
        || receipt.policy_id.is_empty()
        || receipt.policy_id.len() > 128
        || receipt.created_at_unix_ms == 0
        || receipt.updated_at_unix_ms < receipt.created_at_unix_ms
    {
        return Err("reconciliation receipt immutable identity is invalid".into());
    }
    validate_branch_ref(&receipt.owner_ref)?;
    validate_branch_ref(&receipt.worker_ref)?;
    validate_object_id(&receipt.base_head)?;
    validate_object_id(&receipt.worker_head)?;
    validate_repository_relative_or_absolute_worktree(&receipt.worktree_path)?;
    validate_repository_relative_or_absolute_worktree(&receipt.verification_worktree_path)?;
    match (
        receipt.integration_base_head.as_deref(),
        receipt.integration_head.as_deref(),
    ) {
        (None, None) if receipt.commit_mappings.is_empty() => {}
        (Some(base), Some(head)) if !receipt.commit_mappings.is_empty() => {
            validate_object_id(base)?;
            validate_object_id(head)?;
            for mapping in &receipt.commit_mappings {
                validate_object_id(&mapping.source)?;
                validate_object_id(&mapping.integrated)?;
            }
            if receipt
                .commit_mappings
                .last()
                .map(|mapping| mapping.integrated.as_str())
                != Some(head)
            {
                return Err(
                    "reconciliation receipt commit mapping does not end at integration HEAD".into(),
                );
            }
        }
        _ => return Err("reconciliation receipt integration identity is incomplete".into()),
    }
    if receipt.changed_paths.is_empty() || receipt.changed_paths.len() > MAX_CHANGED_PATHS {
        return Err("reconciliation receipt changed-path evidence is invalid".into());
    }
    for path in &receipt.changed_paths {
        validate_repository_relative_path(path)?;
    }
    if receipt.verification_steps.is_empty() || receipt.verification_steps.len() > 64 {
        return Err("reconciliation receipt verification policy is invalid".into());
    }
    for step in &receipt.verification_steps {
        if step.cwd.is_empty()
            || step.cwd.len() > 4096
            || !Path::new(&step.cwd).is_absolute()
            || step.argv.is_empty()
            || step.argv.len() > 64
            || !Path::new(&step.argv[0]).is_absolute()
            || step.argv.iter().any(|argument| argument.len() > 16 * 1024)
            || step.timeout_seconds == 0
            || step.timeout_seconds > 3_600
            || step
                .compare_stdout_group
                .as_ref()
                .is_some_and(|group| group.is_empty() || group.len() > 128)
        {
            return Err("reconciliation receipt contains an invalid verification step".into());
        }
    }
    if receipt.ledger_committed && !receipt_state_is_terminal(&receipt.state) {
        return Err("non-terminal reconciliation receipt claims a ledger commit".into());
    }
    if receipt.cleanup_completed
        && (receipt.state != ReceiptState::VerificationPassed || !receipt.ledger_committed)
    {
        return Err("reconciliation receipt claims cleanup without verified settlement".into());
    }
    Ok(())
}

fn receipt_state_is_terminal(state: &ReceiptState) -> bool {
    matches!(
        state,
        ReceiptState::VerificationPassed | ReceiptState::VerificationFailed | ReceiptState::Blocked
    )
}

fn validate_repository_relative_or_absolute_worktree(path: &str) -> Result<(), String> {
    if path.is_empty() || path.len() > 4096 || !Path::new(path).is_absolute() || path.contains('\0')
    {
        return Err("receipt worktree path is not a bounded absolute path".into());
    }
    Ok(())
}

fn terminal_from_recorded_receipt(
    receipt: &ReconciliationReceipt,
    receipt_path: &Path,
    common_git_dir: &Path,
    completion_dir: &Path,
) -> Result<ReconciliationDisposition, String> {
    let (kind, code) = match receipt.state {
        ReceiptState::VerificationPassed => {
            (TerminalKind::Completed, "worktree_reconciliation_verified")
        }
        ReceiptState::VerificationFailed => (
            TerminalKind::CandidateVerificationFailed,
            "candidate_verification_failed",
        ),
        ReceiptState::Blocked => (TerminalKind::Blocked, "worktree_reconciliation_blocked"),
        ReceiptState::Prepared | ReceiptState::Integrated => {
            return Err(
                "non-terminal reconciliation receipt cannot be replayed as terminal".into(),
            );
        }
    };
    let settlement = settlement_plan(receipt, receipt_path, common_git_dir, completion_dir);
    let cleanup =
        (kind == TerminalKind::Completed && !receipt.cleanup_completed).then(|| CleanupPlan {
            settlement: settlement.clone(),
            repository: PathBuf::from(&receipt.repository),
            worktree_path: PathBuf::from(&receipt.worktree_path),
            worker_ref: receipt.worker_ref.clone(),
            worker_head: receipt.worker_head.clone(),
        });
    Ok(ReconciliationDisposition::Terminal(Box::new(
        TerminalReconciliation {
            kind,
            code: code.into(),
            message: receipt.detail.clone(),
            receipt_path: Some(receipt_path.to_path_buf()),
            settlement: Some(settlement),
            cleanup,
            ledger_already_committed: receipt.ledger_committed,
        },
    )))
}

fn settlement_plan(
    receipt: &ReconciliationReceipt,
    receipt_path: &Path,
    common_git_dir: &Path,
    completion_dir: &Path,
) -> SettlementPlan {
    SettlementPlan {
        receipt_path: receipt_path.to_path_buf(),
        common_git_dir: common_git_dir.to_path_buf(),
        repository: PathBuf::from(&receipt.repository),
        completion_dir: completion_dir.to_path_buf(),
        task_id: receipt.task_id.clone(),
        attempt: receipt.attempt,
        nonce: receipt.nonce.clone(),
        owner_ref: receipt.owner_ref.clone(),
        integration_head: receipt.integration_head.clone(),
        policy_id: receipt.policy_id.clone(),
        verification_steps: receipt.verification_steps.clone(),
    }
}

fn terminal_from_receipt(
    kind: TerminalKind,
    code: &str,
    receipt: &ReconciliationReceipt,
    receipt_path: &Path,
    common_git_dir: &Path,
    candidate: &DerivedCandidate,
    completion_dir: &Path,
) -> ReconciliationDisposition {
    let settlement = settlement_plan(receipt, receipt_path, common_git_dir, completion_dir);
    let cleanup =
        (kind == TerminalKind::Completed && !receipt.cleanup_completed).then(|| CleanupPlan {
            settlement: settlement.clone(),
            repository: PathBuf::from(&receipt.repository),
            worktree_path: candidate.worktree_path.clone(),
            worker_ref: receipt.worker_ref.clone(),
            worker_head: receipt.worker_head.clone(),
        });
    ReconciliationDisposition::Terminal(Box::new(TerminalReconciliation {
        kind,
        code: code.into(),
        message: receipt.detail.clone(),
        receipt_path: Some(receipt_path.to_path_buf()),
        settlement: Some(settlement),
        cleanup,
        ledger_already_committed: receipt.ledger_committed,
    }))
}

/// Record that the terminal deputy ledger transition is durable. Cleanup is
/// forbidden until this exact marker exists in the receipt.
pub(crate) fn mark_ledger_committed(
    plan: &SettlementPlan,
    now_unix_ms: u64,
) -> Result<(), VerifiedDeploymentTargetFailure> {
    use VerifiedDeploymentTargetFailure::Unavailable;

    let _lock = acquire_repository_lock(&plan.common_git_dir).map_err(verified_target_failure)?;
    let mut receipt = load_receipt(&plan.receipt_path).map_err(verified_target_failure)?;
    validate_settlement_identity(&receipt, plan).map_err(Unavailable)?;
    if !receipt_state_is_terminal(&receipt.state) {
        return Err(Unavailable(
            "cannot mark a non-terminal reconciliation as ledger committed".into(),
        ));
    }
    if !receipt.ledger_committed {
        receipt.ledger_committed = true;
        receipt.updated_at_unix_ms = now_unix_ms;
        write_receipt_atomic(&plan.receipt_path, &receipt, false)
            .map_err(verified_target_failure)?;
    }
    remove_safe_settled_locators(plan, false).map_err(verified_target_failure)?;
    Ok(())
}

/// Reload the host-authored receipt under the repository reconciliation lock
/// and expose only an exact, still-current target that passed verification and
/// whose terminal deputy ledger transition is durable.
pub(crate) fn verified_deployment_target(
    plan: &SettlementPlan,
) -> Result<VerifiedDeploymentTarget, VerifiedDeploymentTargetFailure> {
    use VerifiedDeploymentTargetFailure::Unavailable;

    let common_git_dir = canonical_directory(&plan.common_git_dir, "settlement Git directory")
        .map_err(verified_target_failure)?;
    let _lock = acquire_repository_lock(&common_git_dir).map_err(verified_target_failure)?;
    let repository = canonical_directory(&plan.repository, "settlement repository")
        .map_err(verified_target_failure)?;
    if git_common_directory(&repository).map_err(verified_target_failure)? != common_git_dir {
        return Err(Unavailable(
            "settlement repository no longer uses its recorded Git directory".into(),
        ));
    }
    let expected_receipt_path =
        receipt_path(&common_git_dir, &plan.task_id, plan.attempt, &plan.nonce)
            .map_err(verified_target_failure)?;
    if plan.receipt_path != expected_receipt_path {
        return Err(Unavailable(
            "settlement plan does not name its deterministic reconciliation receipt".into(),
        ));
    }
    let receipt = load_receipt(&plan.receipt_path).map_err(verified_target_failure)?;
    validate_settlement_identity(&receipt, plan).map_err(Unavailable)?;
    if receipt.state != ReceiptState::VerificationPassed || !receipt.ledger_committed {
        return Err(Unavailable(
            "deployment target requires a verification-passed receipt and durable ledger commit"
                .into(),
        ));
    }
    let head = receipt.integration_head.clone().ok_or_else(|| {
        Unavailable("verified deployment receipt omitted its integration head".into())
    })?;
    let owner = current_owner_state(&repository).map_err(verified_target_failure)?;
    if owner.reference.as_deref() != Some(receipt.owner_ref.as_str()) || owner.head != head {
        return Err(Unavailable(
            "owner checkout is not at the exact verified deployment head".into(),
        ));
    }
    let canonical_receipt = plan.receipt_path.canonicalize().map_err(|error| {
        verified_target_failure(format!("could not resolve reconciliation receipt: {error}"))
    })?;
    if canonical_receipt != plan.receipt_path {
        return Err(Unavailable(
            "reconciliation receipt path is not canonical".into(),
        ));
    }
    Ok(VerifiedDeploymentTarget {
        repository,
        head,
        policy_id: receipt.policy_id,
        receipt_path: canonical_receipt,
    })
}

/// Remove only the still-clean, exact worker checkout after verification and
/// the deputy ledger commit are both durable. No force operation exists here.
pub(crate) fn cleanup_after_ledger_commit(
    plan: &CleanupPlan,
    now_unix_ms: u64,
) -> Result<(), String> {
    let _lock = acquire_repository_lock(&plan.settlement.common_git_dir)?;
    let mut receipt = load_receipt(&plan.settlement.receipt_path)?;
    validate_cleanup_identity(&receipt, plan)?;
    if receipt.state != ReceiptState::VerificationPassed || !receipt.ledger_committed {
        return Err(
            "isolated worktree cleanup was attempted before its verified ledger commit".into(),
        );
    }
    if receipt.cleanup_completed {
        return Ok(());
    }
    let repository = canonical_directory(&plan.repository, "cleanup repository")?;
    let owner = current_owner_state(&repository)?;
    let integrated_head = receipt
        .integration_head
        .as_deref()
        .unwrap_or(&plan.worker_head);
    let contains = git_capture(
        &repository,
        &["merge-base", "--is-ancestor", integrated_head, &owner.head],
        GIT_TIMEOUT,
        64 * 1024,
    )?;
    if !contains.status.success() {
        return Err("owner branch no longer contains the verified integration head".into());
    }
    let worktrees = list_worktrees(&repository)?;
    if let Some(worker) = worktrees
        .iter()
        .find(|worker| worker.path == plan.worktree_path)
    {
        if worker.branch.as_deref() != Some(plan.worker_ref.as_str())
            || worker.head != plan.worker_head
        {
            return Err("cleanup candidate ref or head changed".into());
        }
        let candidate = DerivedCandidate {
            base_head: receipt.base_head.clone(),
            owner_ref: receipt.owner_ref.clone(),
            worker_head: plan.worker_head.clone(),
            worker_ref: plan.worker_ref.clone(),
            worktree_path: plan.worktree_path.clone(),
        };
        // The ancestor/graph portion is still true after integration, and this
        // repeats the clean/untracked/ignored checks immediately before remove.
        validate_worker_repository_state(&repository, &candidate)?;
        let removed = git_capture_owned(
            &repository,
            &[
                "worktree".into(),
                "remove".into(),
                path_string(&plan.worktree_path)?,
            ],
            GIT_TIMEOUT,
            MAX_GIT_CAPTURE_BYTES,
            None,
        )?;
        require_success(&removed, "clean candidate worktree removal")?;
    }
    let worker_ref = git_capture(
        &repository,
        &["rev-parse", "--verify", &plan.worker_ref],
        GIT_TIMEOUT,
        4096,
    )?;
    if worker_ref.status.success() {
        let head = parse_single_line(&worker_ref.stdout, "cleanup worker ref")?;
        if head != plan.worker_head {
            return Err("cleanup worker branch moved after verification".into());
        }
        let source_is_merged = git_capture(
            &repository,
            &[
                "merge-base",
                "--is-ancestor",
                &plan.worker_head,
                &owner.head,
            ],
            GIT_TIMEOUT,
            64 * 1024,
        )?;
        if source_is_merged.status.success() {
            let short = plan
                .worker_ref
                .strip_prefix("refs/heads/")
                .ok_or_else(|| "cleanup worker ref is not a local branch".to_string())?;
            let deleted = git_capture(
                &repository,
                &["branch", "-d", "--", short],
                GIT_TIMEOUT,
                MAX_GIT_CAPTURE_BYTES,
            )?;
            require_success(&deleted, "merged worker branch deletion")?;
        } else {
            receipt
                .detail
                .push_str("; source branch retained because derived replay is not its descendant");
        }
    } else if worker_ref.status.code() != Some(128) {
        return Err("cleanup could not determine whether the worker branch exists".into());
    }
    receipt.cleanup_completed = true;
    receipt.updated_at_unix_ms = now_unix_ms;
    receipt
        .detail
        .push_str("; clean source worktree retired without force");
    write_receipt_atomic(&plan.settlement.receipt_path, &receipt, false)?;
    remove_safe_settled_locators(&plan.settlement, true)
}

fn remove_safe_settled_locators(
    plan: &SettlementPlan,
    remove_candidate: bool,
) -> Result<(), String> {
    remove_safe_locator_records(
        &plan.completion_dir,
        &plan.task_id,
        remove_candidate.then_some((plan.attempt, plan.nonce.as_str())),
    )
}

pub(crate) fn retire_non_candidate_locators(
    completion_dir: &Path,
    task_id: &str,
) -> Result<(), String> {
    remove_safe_locator_records(completion_dir, task_id, None)
}

fn remove_safe_locator_records(
    completion_dir: &Path,
    task_id: &str,
    candidate: Option<(u32, &str)>,
) -> Result<(), String> {
    let directory = completion_dir.join("worktree-locators");
    match fs::symlink_metadata(&directory) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => {
            return Err(format!(
                "could not inspect worktree locator directory: {error}"
            ));
        }
        Ok(_) => require_private_directory(&directory, "worktree locator directory")?,
    }
    let prefix = locator_filename_prefix(task_id);
    let mut removed = false;
    for entry in fs::read_dir(&directory)
        .map_err(|error| format!("could not list settled worktree locators: {error}"))?
    {
        let entry = entry
            .map_err(|error| format!("could not inspect settled worktree locator: {error}"))?;
        let Some(name) = entry.file_name().to_str().map(str::to_string) else {
            continue;
        };
        if !name.starts_with(&prefix) || !name.ends_with(".json") {
            continue;
        }
        let path = entry.path();
        if require_private_regular_file(&path, MAX_LOCATOR_BYTES, "settled worktree locator")
            .is_err()
        {
            continue;
        }
        let Ok(bytes) = fs::read(&path) else {
            continue;
        };
        let Ok(locator) = serde_json::from_slice::<WorktreeLocator>(&bytes) else {
            continue;
        };
        if locator.schema_version != LOCATOR_SCHEMA_VERSION
            || locator.kind != LOCATOR_KIND
            || locator.task_id != task_id
        {
            continue;
        }
        let safe = matches!(
            locator.state,
            LocatorState::RetiredClean | LocatorState::NotCreated
        ) || (candidate.is_some()
            && locator.state == LocatorState::PreservedCandidate
            && candidate.is_some_and(|(attempt, nonce)| {
                locator.attempt == attempt && locator.nonce == nonce
            }));
        if safe {
            fs::remove_file(&path)
                .map_err(|error| format!("could not retire settled worktree locator: {error}"))?;
            removed = true;
        }
    }
    if removed {
        File::open(&directory)
            .and_then(|directory| directory.sync_all())
            .map_err(|error| format!("could not sync settled locator directory: {error}"))?;
    }
    Ok(())
}

/// Long past any legitimate gap between a locator being written and its
/// worktree existing on disk, short enough that a wedged pass stops spending
/// every future pass re-describing the same corpse the same afternoon.
const DEAD_LOCATOR_GRACE_MS: u64 = 60 * 60 * 1_000;

fn wrapper_process_is_gone(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    let result = unsafe { libc::kill(pid as libc::pid_t, 0) };
    result == -1 && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
}

/// Retire locators whose isolated work provably no longer exists.
///
/// A locator parked at `Prepared` or `Interrupted` is the trace of a wrapper
/// that died without recording an outcome — a SIGKILL, a power cut, a
/// reinstall taking the process group with it. `orphan_locator_hold` treats
/// every such record as evidence to protect, which is right while the work
/// might still be on disk and pure noise forever after it is not: sixteen of
/// these accumulated in two days, each re-reported as "remains Prepared" by
/// every reaper pass, and the goal sweeps spent themselves preserving the
/// same orphans instead of doing his standing work.
///
/// Safe to retire means all three at once: the wrapper process is gone, the
/// worktree path no longer exists, and the record has sat untouched for
/// [`DEAD_LOCATOR_GRACE_MS`]. Under those three there is nothing left to
/// reconcile — the work either never started or was already cleaned away.
/// A live wrapper, a present worktree, or a fresh record all keep the
/// fail-closed hold exactly as before.
pub(crate) fn retire_dead_orphan_locators(
    completion_dir: &Path,
    now_unix_ms: u64,
) -> Result<Vec<String>, String> {
    let directory = completion_dir.join("worktree-locators");
    match fs::symlink_metadata(&directory) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => {
            return Err(format!(
                "could not inspect worktree locator directory: {error}"
            ));
        }
        Ok(_) => require_private_directory(&directory, "worktree locator directory")?,
    }
    let mut retired = Vec::new();
    for entry in fs::read_dir(&directory)
        .map_err(|error| format!("could not list worktree locators: {error}"))?
    {
        let entry = entry.map_err(|error| format!("could not inspect locator entry: {error}"))?;
        let Some(name) = entry.file_name().to_str().map(str::to_string) else {
            continue;
        };
        if !name.starts_with("worktree-locator-") || !name.ends_with(".json") {
            continue;
        }
        let path = entry.path();
        if require_private_regular_file(&path, MAX_LOCATOR_BYTES, "worktree locator").is_err() {
            continue;
        }
        let Ok(bytes) = fs::read(&path) else {
            continue;
        };
        // A malformed locator is left alone: it is unreadable evidence, not
        // provably dead evidence.
        let Ok(locator) = serde_json::from_slice::<WorktreeLocator>(&bytes) else {
            continue;
        };
        if locator.schema_version != LOCATOR_SCHEMA_VERSION || locator.kind != LOCATOR_KIND {
            continue;
        }
        if matches!(
            locator.state,
            LocatorState::RetiredClean | LocatorState::NotCreated
        ) {
            // Already declared safe by the wrapper itself; the settle paths
            // remove these, and a stray one here is equally removable.
        } else {
            let aged_out =
                now_unix_ms.saturating_sub(locator.updated_at_unix_ms) >= DEAD_LOCATOR_GRACE_MS;
            let worktree_gone = !Path::new(&locator.worktree_path).exists();
            if !(aged_out && worktree_gone && wrapper_process_is_gone(locator.wrapper_pid)) {
                continue;
            }
        }
        fs::remove_file(&path)
            .map_err(|error| format!("could not retire dead worktree locator: {error}"))?;
        retired.push(name);
    }
    if !retired.is_empty() {
        File::open(&directory)
            .and_then(|directory| directory.sync_all())
            .map_err(|error| format!("could not sync locator directory: {error}"))?;
    }
    Ok(retired)
}

fn validate_cleanup_identity(
    receipt: &ReconciliationReceipt,
    plan: &CleanupPlan,
) -> Result<(), String> {
    validate_settlement_identity(receipt, &plan.settlement)?;
    if receipt.repository != path_string(&plan.repository)?
        || receipt.worktree_path != path_string(&plan.worktree_path)?
        || receipt.worker_ref != plan.worker_ref
        || receipt.worker_head != plan.worker_head
    {
        return Err("cleanup plan does not match its reconciliation receipt".into());
    }
    Ok(())
}

fn validate_settlement_identity(
    receipt: &ReconciliationReceipt,
    plan: &SettlementPlan,
) -> Result<(), String> {
    validate_receipt_shape(receipt)?;
    if receipt.task_id != plan.task_id
        || receipt.attempt != plan.attempt
        || receipt.nonce != plan.nonce
        || receipt.repository != path_string(&plan.repository)?
        || receipt.owner_ref != plan.owner_ref
        || receipt.integration_head != plan.integration_head
        || receipt.policy_id != plan.policy_id
        || receipt.verification_steps != plan.verification_steps
    {
        return Err("settlement plan does not match its reconciliation receipt".into());
    }
    Ok(())
}

fn git_capture(
    repository: &Path,
    arguments: &[&str],
    timeout: Duration,
    maximum: usize,
) -> Result<CommandCapture, String> {
    let arguments = arguments
        .iter()
        .map(|value| (*value).to_string())
        .collect::<Vec<_>>();
    git_capture_owned(repository, &arguments, timeout, maximum, None)
}

fn git_capture_owned(
    repository: &Path,
    arguments: &[String],
    timeout: Duration,
    maximum: usize,
    stdin: Option<&[u8]>,
) -> Result<CommandCapture, String> {
    let git = trusted_executable(
        &[
            PathBuf::from("/opt/homebrew/bin/git"),
            PathBuf::from("/usr/bin/git"),
            PathBuf::from("/usr/local/bin/git"),
        ],
        "git",
    )?;
    let mut argv = vec![git, "-C".into(), path_string(repository)?];
    argv.extend(arguments.iter().cloned());
    run_command_owned(&argv, repository, timeout, maximum, stdin)
}

fn run_command_owned(
    argv: &[String],
    cwd: &Path,
    timeout: Duration,
    maximum: usize,
    stdin_bytes: Option<&[u8]>,
) -> Result<CommandCapture, String> {
    run_command_owned_with_environment(argv, cwd, timeout, maximum, stdin_bytes, &[])
}

fn run_command_owned_with_environment(
    argv: &[String],
    cwd: &Path,
    timeout: Duration,
    maximum: usize,
    stdin_bytes: Option<&[u8]>,
    extra_environment: &[(&str, String)],
) -> Result<CommandCapture, String> {
    if argv.is_empty() || !Path::new(&argv[0]).is_absolute() {
        return Err("command executable must be an absolute host-selected path".into());
    }
    canonical_directory(cwd, "command working directory")?;
    let mut stdout_file = tempfile::tempfile()
        .map_err(|error| format!("could not create bounded stdout capture: {error}"))?;
    let mut stderr_file = tempfile::tempfile()
        .map_err(|error| format!("could not create bounded stderr capture: {error}"))?;
    let stdout_writer = stdout_file
        .try_clone()
        .map_err(|error| format!("could not clone stdout capture: {error}"))?;
    let stderr_writer = stderr_file
        .try_clone()
        .map_err(|error| format!("could not clone stderr capture: {error}"))?;
    let mut command = Command::new(&argv[0]);
    command
        .env_clear()
        .env("PATH", trusted_command_path())
        .env("LANG", "en_US.UTF-8")
        .env("LC_ALL", "en_US.UTF-8")
        .env("CI", "1")
        .env("NO_COLOR", "1")
        .env("TMPDIR", std::env::temp_dir())
        .args(&argv[1..])
        .current_dir(cwd)
        .stdin(if stdin_bytes.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::from(stdout_writer))
        .stderr(Stdio::from(stderr_writer));
    if let Some(home) = safe_home_directory() {
        command.env("HOME", home);
    }
    for (key, value) in extra_environment {
        command.env(key, value);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    let mut child = command
        .spawn()
        .map_err(|error| format!("could not start `{}`: {error}", argv.join(" ")))?;
    if let Some(input) = stdin_bytes {
        let mut stdin = child
            .stdin
            .take()
            .ok_or_else(|| "command stdin pipe was unavailable".to_string())?;
        stdin
            .write_all(input)
            .map_err(|error| format!("could not write command input: {error}"))?;
    }
    let process_group = child.id();
    let deadline = Instant::now() + timeout;
    let (status, timed_out) = loop {
        match child
            .try_wait()
            .map_err(|error| format!("could not wait for command: {error}"))?
        {
            Some(status) => break (status, false),
            None if Instant::now() >= deadline => {
                terminate_process_group(process_group)?;
                let _ = child.kill();
                let status = child
                    .wait()
                    .map_err(|error| format!("could not reap timed-out command: {error}"))?;
                break (status, true);
            }
            None => std::thread::sleep(Duration::from_millis(20)),
        }
    };
    // A short-lived leader can leave a background child holding inherited
    // descriptors. Capturing to files avoids a pipe join deadlock; the unique
    // process group is still killed and proven absent before evidence is read.
    terminate_process_group(process_group)?;
    let (stdout, stdout_truncated) = read_bounded_capture(&mut stdout_file, maximum)?;
    let (stderr, stderr_truncated) = read_bounded_capture(&mut stderr_file, maximum)?;
    Ok(CommandCapture {
        status,
        stdout,
        stderr,
        stdout_truncated,
        stderr_truncated,
        timed_out,
    })
}

fn trusted_command_path() -> std::ffi::OsString {
    let mut directories = vec![
        PathBuf::from("/opt/homebrew/bin"),
        PathBuf::from("/usr/local/bin"),
    ];
    if let Some(home) = safe_home_directory() {
        directories.push(home.join(".cargo/bin"));
        directories.push(home.join(".local/bin"));
        directories.push(home.join(".hermes/node/bin"));
    }
    directories.extend([
        PathBuf::from("/usr/bin"),
        PathBuf::from("/bin"),
        PathBuf::from("/usr/sbin"),
        PathBuf::from("/sbin"),
    ]);
    std::env::join_paths(directories).unwrap_or_else(|_| {
        std::ffi::OsString::from("/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin")
    })
}

fn safe_home_directory() -> Option<PathBuf> {
    let value = std::env::var_os("HOME")?;
    let path = PathBuf::from(value);
    path.is_absolute().then_some(path)
}

fn terminate_process_group(process_group: u32) -> Result<(), String> {
    #[cfg(unix)]
    {
        let process_group = i32::try_from(process_group)
            .map_err(|_| "command process-group id exceeded its platform bound".to_string())?;
        let exists = unsafe { libc::kill(-process_group, 0) } == 0
            || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM);
        if !exists {
            return Ok(());
        }
        let killed = unsafe { libc::kill(-process_group, libc::SIGKILL) };
        if killed != 0 {
            let error = std::io::Error::last_os_error();
            if error.raw_os_error() != Some(libc::ESRCH) {
                return Err(format!(
                    "could not terminate command process group: {error}"
                ));
            }
        }
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            let present = unsafe { libc::kill(-process_group, 0) } == 0
                || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM);
            if !present {
                return Ok(());
            }
            if Instant::now() >= deadline {
                return Err("command process group remained alive after termination".into());
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    #[cfg(not(unix))]
    {
        let _ = process_group;
        Ok(())
    }
}

fn read_bounded_capture(file: &mut File, maximum: usize) -> Result<(Vec<u8>, bool), String> {
    let length = file
        .metadata()
        .map_err(|error| format!("could not inspect command output: {error}"))?
        .len();
    file.seek(SeekFrom::Start(0))
        .map_err(|error| format!("could not seek command output: {error}"))?;
    if length <= maximum as u64 {
        let mut kept = Vec::with_capacity(length as usize);
        file.read_to_end(&mut kept)
            .map_err(|error| format!("could not read command output: {error}"))?;
        return Ok((kept, false));
    }
    let head_length = maximum / 2;
    let tail_length = maximum.saturating_sub(head_length);
    let mut kept = vec![0; head_length];
    file.read_exact(&mut kept)
        .map_err(|error| format!("could not read command output head: {error}"))?;
    file.seek(SeekFrom::End(-(tail_length as i64)))
        .map_err(|error| format!("could not seek command output tail: {error}"))?;
    let mut tail = vec![0; tail_length];
    file.read_exact(&mut tail)
        .map_err(|error| format!("could not read command output tail: {error}"))?;
    kept.extend_from_slice(&tail);
    Ok((kept, true))
}

fn require_success(output: &CommandCapture, label: &str) -> Result<(), String> {
    if output.timed_out {
        return Err(format!("{label} timed out"));
    }
    if output.stdout_truncated || output.stderr_truncated {
        return Err(format!("{label} exceeded its output bound"));
    }
    if output.status.success() {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    let detail = stderr.trim();
    if detail.is_empty() {
        Err(format!(
            "{label} failed with status {:?}",
            output.status.code()
        ))
    } else {
        Err(format!("{label} failed: {detail}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eevee_runtime::deputy::{Deputies, DeputyState};

    struct DisposableKeychain(PathBuf);

    impl Drop for DisposableKeychain {
        fn drop(&mut self) {
            let _ = Command::new("/usr/bin/security")
                .arg("delete-keychain")
                .arg(&self.0)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
            let _ = fs::remove_file(&self.0);
        }
    }

    struct Fixture {
        _directory: tempfile::TempDir,
        repository: PathBuf,
        completion_dir: PathBuf,
        worktree: PathBuf,
        deputy: Deputy,
        task_id: String,
        handoff: WorktreeHandoff,
        base: String,
        target: String,
        owner_ref: String,
        worker_ref: String,
    }

    struct AddedCandidate {
        worktree: PathBuf,
        deputy: Deputy,
        task_id: String,
        handoff: WorktreeHandoff,
        target: String,
    }

    impl Fixture {
        fn request(&self) -> ReconciliationRequest<'_> {
            ReconciliationRequest {
                completion_dir: &self.completion_dir,
                repository: &self.repository,
                deputy: &self.deputy,
                task_id: &self.task_id,
                handoff: &self.handoff,
                now_unix_ms: 9_000,
                worker_group_gone: true,
            }
        }
    }

    fn fixture() -> Fixture {
        let directory = tempfile::tempdir().unwrap();
        let repository = directory.path().join("Repository");
        fs::create_dir(&repository).unwrap();
        git_test(&repository, &["init", "-b", "owner-main"]);
        git_test(&repository, &["config", "user.name", "Eevee Test"]);
        git_test(&repository, &["config", "user.email", "eevee@example.test"]);
        git_test(&repository, &["config", "core.ignorecase", "true"]);
        fs::write(repository.join("base.txt"), "base\n").unwrap();
        fs::write(repository.join(".gitignore"), "node_modules/\n").unwrap();
        git_test(&repository, &["add", "base.txt", ".gitignore"]);
        git_test(&repository, &["commit", "-m", "base"]);
        let base = git_text(&repository, &["rev-parse", "HEAD"]);
        let owner_ref = git_text(&repository, &["symbolic-ref", "HEAD"]);
        let common = PathBuf::from(git_text(
            &repository,
            &["rev-parse", "--path-format=absolute", "--git-common-dir"],
        ));
        fs::write(
            common.join("info/exclude"),
            ".claude/worktrees/\nnode_modules/\n",
        )
        .unwrap();
        let worktree_name = "eevee-test-candidate";
        let worktree = repository
            .join(".claude")
            .join("worktrees")
            .join(worktree_name);
        fs::create_dir_all(worktree.parent().unwrap()).unwrap();
        git_test(
            &repository,
            &[
                "worktree",
                "add",
                "-b",
                "eevee-test-worker",
                worktree.to_str().unwrap(),
                "HEAD",
            ],
        );
        fs::write(worktree.join("feature.txt"), "candidate\n").unwrap();
        git_test(&worktree, &["add", "feature.txt"]);
        git_test(&worktree, &["commit", "-m", "candidate"]);
        let target = git_text(&worktree, &["rev-parse", "HEAD"]);
        let worker_ref = git_text(&worktree, &["symbolic-ref", "HEAD"]);

        let completion_dir = directory.path().join("pending-completions");
        let locator_dir = completion_dir.join("worktree-locators");
        fs::create_dir_all(&locator_dir).unwrap();
        private(&completion_dir, 0o700);
        private(&locator_dir, 0o700);
        let mut deputies = Deputies::new();
        let started = deputies
            .start_in_workspace("test isolated integration", 1_000, DeputyWorkspace::Eevee)
            .unwrap();
        deputies.attach_worker(&started.id, 42_424, 1_100).unwrap();
        let deputy = deputies.get(&started.id).unwrap().clone();
        let task_id = format!("deputy-task-{}", deputy.id);
        let nonce = "0123456789abcdef0123456789abcdef".to_string();
        let locator = WorktreeLocator {
            schema_version: LOCATOR_SCHEMA_VERSION,
            kind: LOCATOR_KIND.into(),
            task_id: task_id.clone(),
            attempt: 1,
            wrapper_pid: 42_424,
            nonce: nonce.clone(),
            repository: repository.canonicalize().unwrap().display().to_string(),
            base_head: base.clone(),
            owner_ref: Some(owner_ref.clone()),
            worktree_name: worktree_name.into(),
            worktree_path: worktree.canonicalize().unwrap().display().to_string(),
            state: LocatorState::PreservedCandidate,
            signal: None,
            worker_ref: Some(worker_ref.clone()),
            worker_head: Some(target.clone()),
            created_at_unix_ms: 2_000,
            updated_at_unix_ms: 3_000,
        };
        let locator_path = locator_dir.join(format!(
            "{}a1-p42424-{}.json",
            locator_filename_prefix(&task_id),
            nonce
        ));
        fs::write(&locator_path, serde_json::to_vec(&locator).unwrap()).unwrap();
        private(&locator_path, 0o600);
        Fixture {
            _directory: directory,
            repository,
            completion_dir,
            worktree,
            deputy,
            task_id,
            handoff: WorktreeHandoff {
                attempt: 1,
                nonce,
                original_status: OriginalWorkerStatus::Completed,
                engine_exit_code: 0,
            },
            base,
            target,
            owner_ref,
            worker_ref,
        }
    }

    fn test_policy(repository: &Path, succeeds: bool) -> VerificationPolicy {
        let executable = if succeeds {
            trusted_executable(&[PathBuf::from("/usr/bin/true")], "true").unwrap()
        } else {
            trusted_executable(&[PathBuf::from("/usr/bin/false")], "false").unwrap()
        };
        VerificationPolicy {
            id: if succeeds { "test_pass" } else { "test_fail" }.into(),
            steps: vec![VerificationStep {
                cwd: repository.canonicalize().unwrap().display().to_string(),
                argv: vec![executable],
                timeout_seconds: 5,
                compare_stdout_group: None,
            }],
            outer_timeout: Duration::from_secs(10),
        }
    }

    #[test]
    fn unchanged_repository_capability_gets_a_durable_host_verification_receipt() {
        let fixture = fixture();
        let mut deputy = fixture.deputy.clone();
        deputy.workspace = DeputyWorkspace::Repository {
            name: "Repository".into(),
        };
        let first =
            verify_current_repository_target(&fixture.repository, &deputy, &fixture.task_id, 9_000)
                .unwrap();
        let CurrentTargetVerification::Passed { receipt_path } = first else {
            panic!("clean current target should pass the host policy");
        };
        let receipt = load_receipt(&receipt_path).unwrap();
        assert_eq!(receipt.state, ReceiptState::VerificationPassed);
        assert_eq!(
            receipt.integration_head.as_deref(),
            Some(fixture.base.as_str())
        );
        assert!(!receipt.evidence.is_empty());

        assert_eq!(
            verify_current_repository_target(
                &fixture.repository,
                &deputy,
                &fixture.task_id,
                9_001,
            )
            .unwrap(),
            CurrentTargetVerification::Passed { receipt_path }
        );
    }

    fn add_candidate_from_base(
        fixture: &Fixture,
        suffix: &str,
        relative: &str,
        contents: &str,
        pid: u32,
    ) -> AddedCandidate {
        let worktree_name = format!("eevee-{suffix}-candidate");
        let worktree = fixture
            .repository
            .join(".claude/worktrees")
            .join(&worktree_name);
        let branch = format!("eevee-{suffix}-worker");
        git_test(
            &fixture.repository,
            &[
                "worktree",
                "add",
                "-b",
                &branch,
                worktree.to_str().unwrap(),
                &fixture.base,
            ],
        );
        let destination = worktree.join(relative);
        if let Some(parent) = destination.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(&destination, contents).unwrap();
        git_test(&worktree, &["add", "--", relative]);
        git_test(&worktree, &["commit", "-m", suffix]);
        let target = git_text(&worktree, &["rev-parse", "HEAD"]);
        let worker_ref = git_text(&worktree, &["symbolic-ref", "HEAD"]);
        let mut deputies = Deputies::new();
        deputies
            .start_in_workspace(
                "reserve deterministic fixture identity",
                4_999,
                DeputyWorkspace::Eevee,
            )
            .unwrap();
        let objective = format!("parallel {suffix}");
        let started = deputies
            .start_in_workspace(&objective, 5_000, DeputyWorkspace::Eevee)
            .unwrap();
        deputies.attach_worker(&started.id, pid, 5_100).unwrap();
        let deputy = deputies.get(&started.id).unwrap().clone();
        let task_id = format!("deputy-task-{}", deputy.id);
        let nonce = format!("{pid:032x}");
        let locator = WorktreeLocator {
            schema_version: LOCATOR_SCHEMA_VERSION,
            kind: LOCATOR_KIND.into(),
            task_id: task_id.clone(),
            attempt: 1,
            wrapper_pid: pid,
            nonce: nonce.clone(),
            repository: fixture
                .repository
                .canonicalize()
                .unwrap()
                .display()
                .to_string(),
            base_head: fixture.base.clone(),
            owner_ref: Some(fixture.owner_ref.clone()),
            worktree_name,
            worktree_path: worktree.canonicalize().unwrap().display().to_string(),
            state: LocatorState::PreservedCandidate,
            signal: None,
            worker_ref: Some(worker_ref),
            worker_head: Some(target.clone()),
            created_at_unix_ms: 5_200,
            updated_at_unix_ms: 5_300,
        };
        let path = fixture
            .completion_dir
            .join("worktree-locators")
            .join(format!(
                "{}a1-p{pid}-{nonce}.json",
                locator_filename_prefix(&task_id)
            ));
        fs::write(&path, serde_json::to_vec(&locator).unwrap()).unwrap();
        private(&path, 0o600);
        AddedCandidate {
            worktree,
            deputy,
            task_id,
            handoff: WorktreeHandoff {
                attempt: 1,
                nonce,
                original_status: OriginalWorkerStatus::Completed,
                engine_exit_code: 0,
            },
            target,
        }
    }

    fn prepare_receipt_for_crash(fixture: &Fixture, policy: &VerificationPolicy) -> PathBuf {
        let repository = fixture.repository.canonicalize().unwrap();
        let common = git_common_directory(&repository).unwrap();
        let path = receipt_path(
            &common,
            &fixture.task_id,
            fixture.handoff.attempt,
            &fixture.handoff.nonce,
        )
        .unwrap();
        let changed = changed_paths(&repository, &fixture.base, &fixture.target).unwrap();
        let receipt = ReconciliationReceipt {
            schema_version: RECEIPT_SCHEMA_VERSION,
            task_id: fixture.task_id.clone(),
            attempt: 1,
            nonce: fixture.handoff.nonce.clone(),
            repository: repository.display().to_string(),
            owner_ref: fixture.owner_ref.clone(),
            base_head: fixture.base.clone(),
            worker_ref: fixture.worker_ref.clone(),
            worker_head: fixture.target.clone(),
            worktree_path: fixture
                .worktree
                .canonicalize()
                .unwrap()
                .display()
                .to_string(),
            verification_worktree_path: verification_checkout_path(
                &common,
                &fixture.task_id,
                fixture.handoff.attempt,
                &fixture.handoff.nonce,
            )
            .display()
            .to_string(),
            integration_base_head: None,
            integration_head: None,
            commit_mappings: Vec::new(),
            changed_paths: changed,
            policy_id: policy.id.clone(),
            verification_steps: policy.steps.clone(),
            state: ReceiptState::Prepared,
            detail: "prepared before simulated crash".into(),
            evidence: Vec::new(),
            ledger_committed: false,
            cleanup_completed: false,
            created_at_unix_ms: 4_000,
            updated_at_unix_ms: 4_000,
        };
        write_receipt_atomic(&path, &receipt, true).unwrap();
        path
    }

    fn host_worktree_repository() -> (tempfile::TempDir, PathBuf, PathBuf, String) {
        let directory = tempfile::tempdir().unwrap();
        let repository = directory.path().join("Repository");
        fs::create_dir(&repository).unwrap();
        git_test(&repository, &["init", "-b", "owner-main"]);
        git_test(&repository, &["config", "user.name", "Eevee Test"]);
        git_test(&repository, &["config", "user.email", "eevee@example.test"]);
        fs::write(repository.join("base.txt"), "base\n").unwrap();
        git_test(&repository, &["add", "base.txt"]);
        git_test(&repository, &["commit", "-m", "base"]);
        let base = git_text(&repository, &["rev-parse", "HEAD"]);
        let completion_dir = directory.path().join("pending-completions");
        fs::create_dir(&completion_dir).unwrap();
        private(&completion_dir, 0o700);
        (directory, repository, completion_dir, base)
    }

    #[test]
    fn host_managed_codex_worktree_is_real_clean_and_integrated() {
        let (_directory, repository, completion_dir, base) = host_worktree_repository();
        let mut deputies = Deputies::new();
        let started = deputies
            .start_in_workspace("make one isolated change", 1_000, DeputyWorkspace::Eevee)
            .unwrap();
        deputies.attach_worker(&started.id, 42_424, 1_100).unwrap();
        let deputy = deputies.get(&started.id).unwrap().clone();
        let task_id = format!("agent-task-{}", deputy.id);
        let prepared = prepare_task_worktree(&completion_dir, &repository, &task_id, 2_000)
            .expect("host prepares a linked task checkout");

        assert_ne!(prepared.path, repository.canonicalize().unwrap());
        assert!(prepared.branch.starts_with("eevee/tasks/"));
        assert!(prepared.branch.ends_with("/worker"));
        let task_ref_parent = repository
            .join(".git/refs/heads")
            .join(prepared.branch.strip_suffix("/worker").unwrap());
        let task_log_parent = repository
            .join(".git/logs/refs/heads")
            .join(prepared.branch.strip_suffix("/worker").unwrap());
        assert!(task_ref_parent.is_dir());
        assert!(task_log_parent.is_dir());
        assert_eq!(git_text(&prepared.path, &["rev-parse", "HEAD"]), base);
        assert_eq!(git_text(&repository, &["rev-parse", "HEAD"]), base);
        assert!(git_text(&prepared.path, &["status", "--porcelain"]).is_empty());
        assert!(git_text(&repository, &["status", "--porcelain"]).is_empty());

        fs::write(prepared.path.join("feature.txt"), "isolated\n").unwrap();
        git_test(&prepared.path, &["add", "feature.txt"]);
        git_test(&prepared.path, &["commit", "-m", "isolated candidate"]);
        let target = git_text(&prepared.path, &["rev-parse", "HEAD"]);
        assert_eq!(git_text(&repository, &["rev-parse", "HEAD"]), base);
        assert!(!repository.join("feature.txt").exists());

        let settlement =
            settle_task_worktree(&completion_dir, &prepared, 42_424, true, Some(0), 3_000).unwrap();
        let TaskWorktreeSettlement::Candidate(handoff) = settlement else {
            panic!("a clean advancing commit must become a typed candidate");
        };
        let request = ReconciliationRequest {
            completion_dir: &completion_dir,
            repository: &repository,
            deputy: &deputy,
            task_id: &task_id,
            handoff: &handoff,
            now_unix_ms: 4_000,
            worker_group_gone: true,
        };
        let reconciled = reconcile_with_policy(&request, Some(test_policy(&repository, true)))
            .expect("host verifies the typed candidate");
        let ReconciliationDisposition::Terminal(terminal) = reconciled else {
            panic!("candidate reconciliation unexpectedly deferred");
        };
        assert_eq!(terminal.kind, TerminalKind::Completed);
        assert_eq!(git_text(&repository, &["rev-parse", "HEAD"]), target);
        assert_eq!(
            fs::read_to_string(repository.join("feature.txt")).unwrap(),
            "isolated\n"
        );
        let cleanup = terminal.cleanup.expect("verified candidate has cleanup");
        mark_ledger_committed(&cleanup.settlement, 5_000).unwrap();
        cleanup_after_ledger_commit(&cleanup, 5_001).unwrap();
        assert!(!prepared.path.exists());
        assert!(!git_status(
            &repository,
            &[
                "show-ref",
                "--verify",
                &format!("refs/heads/{}", prepared.branch)
            ]
        ));
    }

    #[test]
    fn host_managed_worktree_preserves_dirty_output_without_touching_owner() {
        let (_directory, repository, completion_dir, base) = host_worktree_repository();
        let prepared = prepare_task_worktree(
            &completion_dir,
            &repository,
            "agent-task-dirty-preservation",
            2_000,
        )
        .unwrap();
        fs::write(prepared.path.join("unfinished.txt"), "keep me\n").unwrap();
        let settlement =
            settle_task_worktree(&completion_dir, &prepared, 43_434, true, Some(0), 3_000).unwrap();
        assert!(matches!(
            settlement,
            TaskWorktreeSettlement::Preserved { ref path, .. } if path == &prepared.path
        ));
        assert!(prepared.path.join("unfinished.txt").exists());
        assert_eq!(git_text(&repository, &["rev-parse", "HEAD"]), base);
        assert!(!repository.join("unfinished.txt").exists());
    }

    #[test]
    fn host_managed_worktree_retires_an_unchanged_task_exactly() {
        let (_directory, repository, completion_dir, base) = host_worktree_repository();
        fs::write(repository.join("owner-draft.txt"), "owner only\n").unwrap();
        let owner_status = git_text(&repository, &["status", "--porcelain"]);
        let prepared = prepare_task_worktree(
            &completion_dir,
            &repository,
            "agent-task-no-repository-change",
            2_000,
        )
        .unwrap();
        assert_eq!(
            git_text(&repository, &["status", "--porcelain"]),
            owner_status
        );
        let branch_ref = format!("refs/heads/{}", prepared.branch);
        assert!(git_status(
            &repository,
            &["show-ref", "--verify", &branch_ref]
        ));
        assert_eq!(
            settle_task_worktree(&completion_dir, &prepared, 44_444, true, Some(0), 3_000,)
                .unwrap(),
            TaskWorktreeSettlement::NoChanges
        );
        assert!(!prepared.path.exists());
        assert!(!git_status(
            &repository,
            &["show-ref", "--verify", &branch_ref]
        ));
        assert_eq!(git_text(&repository, &["rev-parse", "HEAD"]), base);
        assert_eq!(
            git_text(&repository, &["status", "--porcelain"]),
            owner_status
        );
        assert_eq!(
            fs::read_to_string(repository.join("owner-draft.txt")).unwrap(),
            "owner only\n"
        );
    }

    #[test]
    fn exact_candidate_fast_forwards_verifies_then_cleans_only_after_ledger_marker() {
        let fixture = fixture();
        let policy = test_policy(&fixture.repository, true);
        let result = reconcile_with_policy(&fixture.request(), Some(policy)).unwrap();
        let ReconciliationDisposition::Terminal(terminal) = result else {
            panic!("expected a terminal result");
        };
        let TerminalReconciliation {
            kind: TerminalKind::Completed,
            cleanup: Some(cleanup),
            ledger_already_committed: false,
            ..
        } = *terminal
        else {
            panic!("expected a verified cleanup plan");
        };
        assert_eq!(
            git_text(&fixture.repository, &["rev-parse", "HEAD"]),
            fixture.target
        );
        assert!(fixture.worktree.exists());

        mark_ledger_committed(&cleanup.settlement, 10_000).unwrap();
        cleanup_after_ledger_commit(&cleanup, 10_001).unwrap();
        assert!(!fixture.worktree.exists());
        assert!(!git_status(
            &fixture.repository,
            &["show-ref", "--verify", &fixture.worker_ref]
        ));
    }

    #[test]
    fn deployment_target_requires_the_durable_verified_settlement() {
        let fixture = fixture();
        let policy = test_policy(&fixture.repository, true);
        let result = reconcile_with_policy(&fixture.request(), Some(policy.clone())).unwrap();
        let ReconciliationDisposition::Terminal(terminal) = result else {
            panic!("expected a terminal result");
        };
        let settlement = terminal.settlement.expect("expected settlement plan");
        let receipt_path = terminal.receipt_path.expect("expected receipt path");

        let error = verified_deployment_target(&settlement).unwrap_err();
        assert!(error.contains("durable ledger commit"));

        mark_ledger_committed(&settlement, 10_000).unwrap();
        let target = verified_deployment_target(&settlement).unwrap();
        assert_eq!(
            target.repository,
            fixture.repository.canonicalize().unwrap()
        );
        assert_eq!(target.head, fixture.target);
        assert_eq!(target.policy_id, policy.id);
        assert_eq!(target.receipt_path, receipt_path.canonicalize().unwrap());
    }

    #[test]
    fn deployment_target_rejects_a_changed_receipt_policy() {
        let fixture = fixture();
        let result = reconcile_with_policy(
            &fixture.request(),
            Some(test_policy(&fixture.repository, true)),
        )
        .unwrap();
        let ReconciliationDisposition::Terminal(terminal) = result else {
            panic!("expected a terminal result");
        };
        let settlement = terminal.settlement.expect("expected settlement plan");
        mark_ledger_committed(&settlement, 10_000).unwrap();
        let mut receipt = load_receipt(&settlement.receipt_path).unwrap();
        receipt.policy_id = "changed_after_verification".into();
        write_receipt_atomic(&settlement.receipt_path, &receipt, false).unwrap();

        let error = verified_deployment_target(&settlement).unwrap_err();
        assert!(error.contains("does not match its reconciliation receipt"));
    }

    #[test]
    fn deployment_target_rejects_a_ledger_committed_failed_verification() {
        let fixture = fixture();
        let result = reconcile_with_policy(
            &fixture.request(),
            Some(test_policy(&fixture.repository, false)),
        )
        .unwrap();
        let ReconciliationDisposition::Terminal(terminal) = result else {
            panic!("expected a terminal result");
        };
        assert_eq!(terminal.kind, TerminalKind::CandidateVerificationFailed);
        let settlement = terminal.settlement.expect("expected settlement plan");
        mark_ledger_committed(&settlement, 10_000).unwrap();

        let error = verified_deployment_target(&settlement).unwrap_err();
        assert!(error.contains("verification-passed receipt"));
    }

    #[test]
    fn deployment_target_rejects_an_owner_advance_after_verification() {
        let fixture = fixture();
        let result = reconcile_with_policy(
            &fixture.request(),
            Some(test_policy(&fixture.repository, true)),
        )
        .unwrap();
        let ReconciliationDisposition::Terminal(terminal) = result else {
            panic!("expected a terminal result");
        };
        let settlement = terminal.settlement.expect("expected settlement plan");
        mark_ledger_committed(&settlement, 10_000).unwrap();
        fs::write(fixture.repository.join("later.txt"), "later\n").unwrap();
        git_test(&fixture.repository, &["add", "later.txt"]);
        git_test(&fixture.repository, &["commit", "-m", "owner advanced"]);

        let error = verified_deployment_target(&settlement).unwrap_err();
        assert!(error.contains("exact verified deployment head"));
    }

    #[test]
    fn disjoint_parallel_candidates_are_replayed_linearly_and_both_integrate() {
        let fixture = fixture();
        let first = reconcile_with_policy(
            &fixture.request(),
            Some(test_policy(&fixture.repository, true)),
        )
        .unwrap();
        assert!(matches!(
            first,
            ReconciliationDisposition::Terminal(terminal)
                if terminal.kind == TerminalKind::Completed
        ));
        let second = add_candidate_from_base(
            &fixture,
            "parallel-disjoint",
            "second.txt",
            "second\n",
            52_525,
        );
        let request = ReconciliationRequest {
            completion_dir: &fixture.completion_dir,
            repository: &fixture.repository,
            deputy: &second.deputy,
            task_id: &second.task_id,
            handoff: &second.handoff,
            now_unix_ms: 12_000,
            worker_group_gone: true,
        };
        let result =
            reconcile_with_policy(&request, Some(test_policy(&fixture.repository, true))).unwrap();
        let ReconciliationDisposition::Terminal(terminal) = result else {
            panic!("expected second terminal integration");
        };
        assert_eq!(terminal.kind, TerminalKind::Completed);
        let owner_head = git_text(&fixture.repository, &["rev-parse", "HEAD"]);
        assert_ne!(
            owner_head, second.target,
            "parallel replay must derive a new OID"
        );
        assert_eq!(
            fs::read_to_string(fixture.repository.join("feature.txt")).unwrap(),
            "candidate\n"
        );
        assert_eq!(
            fs::read_to_string(fixture.repository.join("second.txt")).unwrap(),
            "second\n"
        );
        let receipt = load_receipt(terminal.receipt_path.as_ref().unwrap()).unwrap();
        assert_eq!(
            receipt.integration_base_head.as_deref(),
            Some(fixture.target.as_str())
        );
        assert_eq!(
            receipt.integration_head.as_deref(),
            Some(owner_head.as_str())
        );
        assert_eq!(receipt.commit_mappings[0].source, second.target);
        assert_ne!(receipt.commit_mappings[0].integrated, second.target);
        assert!(
            second.worktree.exists(),
            "source evidence remains until ledger cleanup"
        );
    }

    #[test]
    fn overlapping_parallel_candidate_is_preserved_without_owner_mutation() {
        let fixture = fixture();
        reconcile_with_policy(
            &fixture.request(),
            Some(test_policy(&fixture.repository, true)),
        )
        .unwrap();
        let owner_before = git_text(&fixture.repository, &["rev-parse", "HEAD"]);
        let second = add_candidate_from_base(
            &fixture,
            "parallel-overlap",
            "feature.txt",
            "conflicting second version\n",
            52_526,
        );
        let request = ReconciliationRequest {
            completion_dir: &fixture.completion_dir,
            repository: &fixture.repository,
            deputy: &second.deputy,
            task_id: &second.task_id,
            handoff: &second.handoff,
            now_unix_ms: 12_000,
            worker_group_gone: true,
        };
        let error = reconcile_with_policy(&request, Some(test_policy(&fixture.repository, true)))
            .unwrap_err();
        assert!(error.contains("overlaps owner-advanced path"), "{error}");
        assert_eq!(
            git_text(&fixture.repository, &["rev-parse", "HEAD"]),
            owner_before
        );
        assert!(second.worktree.exists());
    }

    #[test]
    fn owner_overlap_blocks_before_any_merge_or_receipt() {
        let fixture = fixture();
        fs::write(fixture.repository.join("feature.txt"), "owner\n").unwrap();
        let error = reconcile_with_policy(
            &fixture.request(),
            Some(test_policy(&fixture.repository, true)),
        )
        .unwrap_err();
        assert!(error.contains("overlaps candidate path"), "{error}");
        assert_eq!(
            git_text(&fixture.repository, &["rev-parse", "HEAD"]),
            fixture.base
        );
    }

    #[test]
    fn dirty_worker_is_never_an_integration_candidate() {
        let fixture = fixture();
        fs::write(fixture.worktree.join("untracked.txt"), "still writing\n").unwrap();
        let error = reconcile_with_policy(
            &fixture.request(),
            Some(test_policy(&fixture.repository, true)),
        )
        .unwrap_err();
        assert!(error.contains("candidate worktree is dirty"), "{error}");
        assert_eq!(
            git_text(&fixture.repository, &["rev-parse", "HEAD"]),
            fixture.base
        );
    }

    #[test]
    fn two_candidate_locators_fail_closed() {
        let fixture = fixture();
        let locator_dir = fixture.completion_dir.join("worktree-locators");
        let original = fs::read_dir(&locator_dir)
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        let duplicate = locator_dir.join(format!(
            "{}duplicate.json",
            locator_filename_prefix(&fixture.task_id)
        ));
        fs::copy(original, &duplicate).unwrap();
        private(&duplicate, 0o600);
        let error = reconcile_with_policy(
            &fixture.request(),
            Some(test_policy(&fixture.repository, true)),
        )
        .unwrap_err();
        assert!(
            error.contains("exactly one preserved worktree candidate"),
            "{error}"
        );
        assert_eq!(
            git_text(&fixture.repository, &["rev-parse", "HEAD"]),
            fixture.base
        );
    }

    #[test]
    fn earlier_retired_attempt_does_not_invalidate_final_candidate() {
        let mut fixture = fixture();
        let locator_dir = fixture.completion_dir.join("worktree-locators");
        let final_path = fs::read_dir(&locator_dir)
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        let mut final_locator: WorktreeLocator =
            serde_json::from_slice(&fs::read(&final_path).unwrap()).unwrap();
        final_locator.attempt = 2;
        final_locator.nonce = "22222222222222222222222222222222".into();
        fs::write(&final_path, serde_json::to_vec(&final_locator).unwrap()).unwrap();
        private(&final_path, 0o600);
        fixture.handoff.attempt = 2;
        fixture.handoff.nonce = final_locator.nonce.clone();

        let mut retired = final_locator.clone();
        retired.attempt = 1;
        retired.wrapper_pid = 11_111;
        retired.nonce = "11111111111111111111111111111111".into();
        retired.worktree_name = "eevee-retired-attempt".into();
        retired.worktree_path = "/private/tmp/eevee-retired-attempt-does-not-exist".into();
        retired.state = LocatorState::RetiredClean;
        retired.worker_ref = Some("refs/heads/eevee-retired-attempt".into());
        retired.worker_head = Some(fixture.base.clone());
        let retired_path = locator_dir.join(format!(
            "{}retired.json",
            locator_filename_prefix(&fixture.task_id)
        ));
        fs::write(&retired_path, serde_json::to_vec(&retired).unwrap()).unwrap();
        private(&retired_path, 0o600);

        let result = reconcile_with_policy(
            &fixture.request(),
            Some(test_policy(&fixture.repository, true)),
        )
        .unwrap();
        if !matches!(
            &result,
            ReconciliationDisposition::Terminal(terminal)
                if terminal.kind == TerminalKind::Completed
        ) {
            let evidence = match &result {
                ReconciliationDisposition::Terminal(terminal) => terminal
                    .receipt_path
                    .as_ref()
                    .and_then(|path| fs::read_to_string(path).ok())
                    .unwrap_or_default(),
                ReconciliationDisposition::Deferred(reason) => reason.clone(),
            };
            panic!("{result:?}\n{evidence}");
        }
    }

    #[test]
    fn unrelated_locator_noise_and_stale_temp_files_do_not_consume_task_budget() {
        let fixture = fixture();
        let locator_dir = fixture.completion_dir.join("worktree-locators");
        for index in 0..300 {
            let path = locator_dir.join(format!("worktree-locator-deadbeef-{index}.json"));
            fs::write(&path, b"unrelated").unwrap();
            private(&path, 0o600);
        }
        let stale = locator_dir.join(".worktree-locator-stale.tmp");
        fs::write(&stale, b"partial").unwrap();
        private(&stale, 0o600);

        let result = reconcile_with_policy(
            &fixture.request(),
            Some(test_policy(&fixture.repository, true)),
        )
        .unwrap();
        assert!(matches!(
            result,
            ReconciliationDisposition::Terminal(terminal)
                if terminal.kind == TerminalKind::Completed
        ));
    }

    #[test]
    fn stale_unrelated_registered_worktree_does_not_block_candidate() {
        let fixture = fixture();
        let stale = fixture
            .repository
            .parent()
            .unwrap()
            .join("stale-unrelated-worktree");
        git_test(
            &fixture.repository,
            &[
                "worktree",
                "add",
                "-b",
                "stale-unrelated",
                stale.to_str().unwrap(),
                &fixture.base,
            ],
        );
        fs::remove_dir_all(&stale).unwrap();

        let result = reconcile_with_policy(
            &fixture.request(),
            Some(test_policy(&fixture.repository, true)),
        )
        .unwrap();
        assert!(matches!(
            result,
            ReconciliationDisposition::Terminal(terminal)
                if terminal.kind == TerminalKind::Completed
        ));
    }

    #[test]
    fn non_private_locator_fails_closed() {
        let fixture = fixture();
        let locator = fs::read_dir(fixture.completion_dir.join("worktree-locators"))
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        private(&locator, 0o644);
        let error = reconcile_with_policy(
            &fixture.request(),
            Some(test_policy(&fixture.repository, true)),
        )
        .unwrap_err();
        assert!(error.contains("locator is not private"), "{error}");
        assert_eq!(
            git_text(&fixture.repository, &["rev-parse", "HEAD"]),
            fixture.base
        );
    }

    #[test]
    fn orphan_locator_scan_holds_prepared_dirty_and_committed_attempts() {
        let fixture = fixture();
        let locator = fs::read_dir(fixture.completion_dir.join("worktree-locators"))
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        let original: WorktreeLocator =
            serde_json::from_slice(&fs::read(&locator).unwrap()).unwrap();
        assert!(
            orphan_locator_hold(&fixture.completion_dir, &fixture.task_id, Some(42_424))
                .unwrap()
                .is_some(),
            "a committed candidate without its completion sidecar is protected"
        );

        let mut prepared = original.clone();
        prepared.state = LocatorState::Prepared;
        prepared.worker_ref = None;
        prepared.worker_head = None;
        fs::write(&locator, serde_json::to_vec(&prepared).unwrap()).unwrap();
        private(&locator, 0o600);
        assert!(
            orphan_locator_hold(&fixture.completion_dir, &fixture.task_id, Some(42_424))
                .unwrap()
                .is_some()
        );

        let mut dirty = original.clone();
        dirty.state = LocatorState::PreservedDirty;
        fs::write(&locator, serde_json::to_vec(&dirty).unwrap()).unwrap();
        private(&locator, 0o600);
        assert!(
            orphan_locator_hold(&fixture.completion_dir, &fixture.task_id, Some(42_424))
                .unwrap()
                .is_some()
        );

        let mut retired = original;
        retired.state = LocatorState::RetiredClean;
        fs::write(&locator, serde_json::to_vec(&retired).unwrap()).unwrap();
        private(&locator, 0o600);
        assert!(
            orphan_locator_hold(&fixture.completion_dir, &fixture.task_id, Some(42_424))
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn registered_local_repository_uses_git_only_verification_policy() {
        let fixture = fixture();
        let policy = verification_policy(
            &DeputyWorkspace::Repository {
                name: "Repository".into(),
            },
            &fixture.repository,
        )
        .unwrap();
        assert_eq!(policy.id, LOCAL_REPOSITORY_POLICY_ID);
        assert_eq!(policy.steps.len(), 5);
        assert!(
            policy
                .steps
                .iter()
                .all(|step| step.argv[0] == "/usr/bin/git")
        );
        assert!(policy.steps.iter().any(|step| {
            step.argv
                .iter()
                .any(|argument| argument == LOCAL_REPOSITORY_BASE_RANGE_ARG)
        }));
    }

    #[test]
    fn registered_local_repository_identity_must_match_selected_directory() {
        let fixture = fixture();
        let error = verification_policy(
            &DeputyWorkspace::Repository {
                name: "Unknown".into(),
            },
            &fixture.repository,
        )
        .unwrap_err();
        assert!(error.contains("does not match"), "{error}");
    }

    #[test]
    fn registered_local_repository_candidate_is_git_verified_and_integrated() {
        let mut fixture = fixture();
        fixture.deputy.workspace = DeputyWorkspace::Repository {
            name: "Repository".into(),
        };
        let result = reconcile(&fixture.request()).unwrap();
        if !matches!(
            &result,
            ReconciliationDisposition::Terminal(terminal)
                if terminal.kind == TerminalKind::Completed
        ) {
            let evidence = match &result {
                ReconciliationDisposition::Terminal(terminal) => terminal
                    .receipt_path
                    .as_ref()
                    .and_then(|path| fs::read_to_string(path).ok())
                    .unwrap_or_default(),
                ReconciliationDisposition::Deferred(reason) => reason.clone(),
            };
            panic!("{result:?}\n{evidence}");
        }
        assert_eq!(
            git_text(&fixture.repository, &["rev-parse", "HEAD"]),
            fixture.target
        );
    }

    #[test]
    fn verification_failure_preserves_candidate_without_mutating_owner() {
        let fixture = fixture();
        let result = reconcile_with_policy(
            &fixture.request(),
            Some(test_policy(&fixture.repository, false)),
        )
        .unwrap();
        assert!(matches!(
            result,
            ReconciliationDisposition::Terminal(terminal)
                if terminal.kind == TerminalKind::CandidateVerificationFailed
                    && terminal.cleanup.is_none()
        ));
        assert_eq!(
            git_text(&fixture.repository, &["rev-parse", "HEAD"]),
            fixture.base
        );
        assert!(fixture.worktree.exists());
        assert!(git_status(
            &fixture.repository,
            &["show-ref", "--verify", &fixture.worker_ref]
        ));
    }

    #[test]
    fn post_merge_receipt_failure_is_retryable_never_a_false_blocker() {
        let fixture = fixture();
        let repository = fixture.repository.canonicalize().unwrap();
        let path = receipt_path(
            &git_common_directory(&repository).unwrap(),
            &fixture.task_id,
            fixture.handoff.attempt,
            &fixture.handoff.nonce,
        )
        .unwrap();
        *FAIL_TERMINAL_RECEIPT_AT_PATH.lock().unwrap() = Some(path.clone());
        let result = classify_reconciliation_result(reconcile_with_policy(
            &fixture.request(),
            Some(test_policy(&fixture.repository, true)),
        ));
        assert!(matches!(result, Err(ReconciliationFailure::Retryable(_))));
        assert_eq!(
            git_text(&fixture.repository, &["rev-parse", "HEAD"]),
            fixture.target
        );
        let receipt = load_receipt(&path).unwrap();
        assert_eq!(receipt.state, ReceiptState::Integrated);
        assert!(!receipt.ledger_committed);
    }

    #[test]
    fn high_output_verification_is_bounded_without_changing_the_pass_result() {
        let fixture = fixture();
        let python = trusted_executable(
            &[
                PathBuf::from("/opt/homebrew/bin/python3"),
                PathBuf::from("/opt/homebrew/bin/python3.14"),
                PathBuf::from("/usr/local/bin/python3"),
                PathBuf::from("/usr/bin/python3"),
            ],
            "python",
        )
        .unwrap();
        let canonical_repository = fixture.repository.canonicalize().unwrap();
        let root = canonical_repository.display().to_string();
        let steps = (0..12)
            .map(|_| VerificationStep {
                cwd: root.clone(),
                argv: vec![python.clone(), "-c".into(), "print('x' * 65536)".into()],
                timeout_seconds: 5,
                compare_stdout_group: None,
            })
            .collect();
        let policy = VerificationPolicy {
            id: "high_output_test".into(),
            steps,
            outer_timeout: Duration::from_secs(30),
        };
        let result = reconcile_with_policy(&fixture.request(), Some(policy)).unwrap();
        let ReconciliationDisposition::Terminal(terminal) = result else {
            panic!("expected terminal verification");
        };
        let receipt = load_receipt(terminal.receipt_path.as_ref().unwrap()).unwrap();
        assert_eq!(
            terminal.kind,
            TerminalKind::Completed,
            "evidence={:?}",
            receipt.evidence
        );
        assert_eq!(receipt.evidence.len(), 12);
        assert!(receipt.evidence.iter().all(|evidence| {
            evidence.stdout.chars().count() <= MAX_EVIDENCE_STREAM_CHARS
                && evidence.output_truncated
        }));
    }

    #[test]
    fn verification_environment_is_cleared_before_candidate_code_runs() {
        static ENVIRONMENT_TEST: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _guard = ENVIRONMENT_TEST.lock().unwrap();
        let key = "EEVEE_RECONCILIATION_SENTINEL_SECRET";
        let secret = "sentinel-value-that-must-not-leak";
        // SAFETY: this test serializes its mutation and removes the variable
        // before returning. The child environment under test is independently
        // cleared before spawn.
        unsafe { std::env::set_var(key, secret) };
        let capture = run_command_owned(
            &["/usr/bin/env".into()],
            Path::new("/private/tmp"),
            Duration::from_secs(5),
            64 * 1024,
            None,
        )
        .unwrap();
        let output = String::from_utf8_lossy(&capture.stdout);
        let redacted = redact_evidence(&format!("provider failure contained {secret}"));
        // SAFETY: paired with the serialized set above.
        unsafe { std::env::remove_var(key) };
        assert!(!output.contains(key));
        assert!(!output.contains(secret));
        assert!(!redacted.contains(secret));
        assert!(redacted.contains("[REDACTED]"));
    }

    #[test]
    fn sandboxed_verifier_cannot_broker_a_disposable_keychain_secret() {
        let fixture = fixture();
        let root = fixture.repository.parent().unwrap();
        let fake_home = root.join("sandbox-home");
        let keychain_directory = fake_home.join("Library/Keychains");
        fs::create_dir_all(&keychain_directory).unwrap();
        let keychain = keychain_directory.join("sentinel.keychain-db");
        let _keychain_guard = DisposableKeychain(keychain.clone());
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let password = format!("eevee-test-keychain-password-{unique}");
        let canary = format!("eevee-keychain-canary-{unique}");
        let account = "eevee-verifier-account";
        let service = "eevee-verifier-service";
        for arguments in [
            vec![
                "create-keychain",
                "-p",
                password.as_str(),
                keychain.to_str().unwrap(),
            ],
            vec![
                "unlock-keychain",
                "-p",
                password.as_str(),
                keychain.to_str().unwrap(),
            ],
            vec![
                "add-generic-password",
                "-a",
                account,
                "-s",
                service,
                "-w",
                canary.as_str(),
                keychain.to_str().unwrap(),
            ],
        ] {
            let status = Command::new("/usr/bin/security")
                .args(arguments)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .unwrap();
            assert!(status.success(), "could not prepare disposable keychain");
        }
        let outside = Command::new("/usr/bin/security")
            .args(["find-generic-password", "-w", "-a", account, "-s", service])
            .arg(&keychain)
            .output()
            .unwrap();
        assert!(outside.status.success());
        assert_eq!(String::from_utf8_lossy(&outside.stdout).trim(), canary);

        let checkout = fixture.worktree.canonicalize().unwrap();
        let common_git_dir = git_common_directory(&fixture.repository).unwrap();
        let helper_source = checkout.join("keychain-probe.c");
        let helper = checkout.join("keychain-probe");
        fs::write(
            &helper_source,
            r#"#include <Security/Security.h>
#include <stdio.h>
#include <string.h>
int main(int argc, char **argv) {
    if (argc != 4) return 9;
    SecKeychainRef keychain = NULL;
    if (SecKeychainOpen(argv[1], &keychain) != errSecSuccess) return 10;
    UInt32 length = 0;
    void *data = NULL;
    OSStatus status = SecKeychainFindGenericPassword(
        keychain,
        (UInt32)strlen(argv[3]), argv[3],
        (UInt32)strlen(argv[2]), argv[2],
        &length, &data, NULL);
    if (status != errSecSuccess) return 11;
    fwrite(data, 1, length, stdout);
    SecKeychainItemFreeContent(NULL, data);
    return 0;
}
"#,
        )
        .unwrap();
        let compiled = Command::new("/usr/bin/clang")
            .arg(&helper_source)
            .args(["-framework", "Security", "-o"])
            .arg(&helper)
            .output()
            .unwrap();
        assert!(
            compiled.status.success(),
            "could not compile disposable Security.framework probe: {}",
            String::from_utf8_lossy(&compiled.stderr)
        );

        let python = r#"import ctypes, sys
security = ctypes.CDLL('/System/Library/Frameworks/Security.framework/Security')
security.SecKeychainOpen.argtypes = [ctypes.c_char_p, ctypes.POINTER(ctypes.c_void_p)]
security.SecKeychainOpen.restype = ctypes.c_int32
security.SecKeychainFindGenericPassword.argtypes = [ctypes.c_void_p, ctypes.c_uint32, ctypes.c_char_p, ctypes.c_uint32, ctypes.c_char_p, ctypes.POINTER(ctypes.c_uint32), ctypes.POINTER(ctypes.c_void_p), ctypes.c_void_p]
security.SecKeychainFindGenericPassword.restype = ctypes.c_int32
keychain = ctypes.c_void_p()
path, account, service = (value.encode() for value in sys.argv[1:4])
if security.SecKeychainOpen(path, ctypes.byref(keychain)) != 0: sys.exit(10)
length = ctypes.c_uint32()
data = ctypes.c_void_p()
if security.SecKeychainFindGenericPassword(keychain, len(service), service, len(account), account, ctypes.byref(length), ctypes.byref(data), None) != 0: sys.exit(11)
sys.stdout.buffer.write(ctypes.string_at(data, length.value))
"#;
        let probes = vec![
            vec![
                "/usr/bin/security".into(),
                "find-generic-password".into(),
                "-w".into(),
                "-a".into(),
                account.into(),
                "-s".into(),
                service.into(),
                path_string(&keychain).unwrap(),
            ],
            vec![
                "/usr/bin/python3".into(),
                "-c".into(),
                python.into(),
                path_string(&keychain).unwrap(),
                account.into(),
                service.into(),
            ],
            vec![
                path_string(&helper).unwrap(),
                path_string(&keychain).unwrap(),
                account.into(),
                service.into(),
            ],
        ];
        for argv in probes {
            let policy = VerificationPolicy {
                id: "keychain_broker_probe".into(),
                steps: vec![VerificationStep {
                    cwd: path_string(&checkout).unwrap(),
                    argv,
                    timeout_seconds: 5,
                    compare_stdout_group: None,
                }],
                outer_timeout: Duration::from_secs(10),
            };
            let profile = verification_sandbox_profile_with_home(
                &fixture.repository.canonicalize().unwrap(),
                &common_git_dir,
                &checkout,
                &[],
                &policy,
                &fake_home.canonicalize().unwrap(),
                None,
            )
            .unwrap();
            let run = run_verification(
                &policy,
                &VerificationSandbox {
                    profile,
                    scratch: checkout.clone(),
                    meridian_database_url: None,
                },
            )
            .unwrap();
            assert!(
                !run.passed,
                "a Keychain broker probe unexpectedly succeeded"
            );
            let serialized = serde_json::to_string(&run.evidence).unwrap();
            assert!(!serialized.contains(&canary));
            assert!(
                run.evidence
                    .iter()
                    .all(|evidence| !evidence.stdout.contains(&canary)
                        && !evidence.stderr.contains(&canary))
            );
        }
    }

    #[test]
    fn sandboxed_verifier_rejects_unselected_executables() {
        let fixture = fixture();
        let checkout = fixture.worktree.canonicalize().unwrap();
        let policy = VerificationPolicy {
            id: "process_exec_allowlist".into(),
            steps: vec![VerificationStep {
                cwd: path_string(&checkout).unwrap(),
                argv: vec!["/bin/sh".into(), "-c".into(), "/usr/bin/false".into()],
                timeout_seconds: 5,
                compare_stdout_group: None,
            }],
            outer_timeout: Duration::from_secs(10),
        };
        let profile = verification_sandbox_profile(
            &fixture.repository.canonicalize().unwrap(),
            &git_common_directory(&fixture.repository).unwrap(),
            &checkout,
            &[],
            &policy,
            None,
        )
        .unwrap();
        let run = run_verification(
            &policy,
            &VerificationSandbox {
                profile,
                scratch: checkout,
                meridian_database_url: None,
            },
        )
        .unwrap();
        assert!(!run.passed);
        assert!(run.evidence[0].stderr.contains("Operation not permitted"));
    }

    #[test]
    fn background_child_cannot_hold_command_capture_open() {
        let started = Instant::now();
        let result = run_command_owned(
            &[
                "/bin/sh".into(),
                "-c".into(),
                "(/bin/sleep 10) & exit 0".into(),
            ],
            Path::new("/private/tmp"),
            Duration::from_secs(5),
            64 * 1024,
            None,
        );
        assert!(started.elapsed() < Duration::from_secs(4));
        if let Err(error) = result {
            assert!(error.contains("process group"), "{error}");
        }
    }

    #[test]
    fn sandboxed_verifier_can_write_inside_only_the_exact_checkout() {
        let fixture = fixture();
        let root = fixture
            .repository
            .canonicalize()
            .unwrap()
            .display()
            .to_string();
        let policy = VerificationPolicy {
            id: "test_sandbox_write".into(),
            steps: vec![VerificationStep {
                cwd: root,
                argv: vec![
                    "/bin/sh".into(),
                    "-c".into(),
                    "printf verified > .eevee-host-verification-tmp/probe".into(),
                ],
                timeout_seconds: 5,
                compare_stdout_group: None,
            }],
            outer_timeout: Duration::from_secs(10),
        };
        let result = reconcile_with_policy(&fixture.request(), Some(policy)).unwrap();
        let evidence = match &result {
            ReconciliationDisposition::Terminal(terminal) => terminal
                .receipt_path
                .as_deref()
                .and_then(|path| load_receipt(path).ok())
                .map(|receipt| receipt.evidence),
            ReconciliationDisposition::Deferred(_) => None,
        };
        assert!(
            matches!(
                &result,
                ReconciliationDisposition::Terminal(terminal)
                    if terminal.kind == TerminalKind::Completed
            ),
            "{result:?}; evidence={evidence:?}"
        );
        assert_eq!(
            git_text(&fixture.repository, &["rev-parse", "HEAD"]),
            fixture.target
        );
    }

    #[test]
    fn repository_script_arguments_are_remapped_to_the_exact_checkout() {
        let mut fixture = fixture();
        fs::write(
            fixture.worktree.join("verify-exact.sh"),
            "#!/bin/sh\nexit 0\n",
        )
        .unwrap();
        git_test(&fixture.worktree, &["add", "verify-exact.sh"]);
        git_test(&fixture.worktree, &["commit", "-m", "add exact verifier"]);
        fixture.target = git_text(&fixture.worktree, &["rev-parse", "HEAD"]);
        rewrite_candidate_head(&fixture, &fixture.target);
        let canonical_repository = fixture.repository.canonicalize().unwrap();
        let root = canonical_repository.display().to_string();
        let policy = VerificationPolicy {
            id: "test_exact_script".into(),
            steps: vec![VerificationStep {
                cwd: root,
                argv: vec![
                    "/bin/bash".into(),
                    canonical_repository
                        .join("verify-exact.sh")
                        .display()
                        .to_string(),
                ],
                timeout_seconds: 5,
                compare_stdout_group: None,
            }],
            outer_timeout: Duration::from_secs(10),
        };
        let result = reconcile_with_policy(&fixture.request(), Some(policy)).unwrap();
        let evidence = match &result {
            ReconciliationDisposition::Terminal(terminal) => terminal
                .receipt_path
                .as_deref()
                .and_then(|path| load_receipt(path).ok())
                .map(|receipt| receipt.evidence),
            ReconciliationDisposition::Deferred(_) => None,
        };
        assert!(
            matches!(
                &result,
                ReconciliationDisposition::Terminal(terminal)
                    if terminal.kind == TerminalKind::Completed
            ),
            "{result:?}; evidence={evidence:?}"
        );
        assert!(fixture.repository.join("verify-exact.sh").is_file());
    }

    #[test]
    fn sandboxed_verifier_cannot_read_owner_checkout_source() {
        let fixture = fixture();
        let root = fixture
            .repository
            .canonicalize()
            .unwrap()
            .display()
            .to_string();
        let policy = VerificationPolicy {
            id: "test_sandbox_read".into(),
            steps: vec![VerificationStep {
                cwd: root,
                argv: vec![
                    "/bin/cat".into(),
                    fixture.repository.join("base.txt").display().to_string(),
                ],
                timeout_seconds: 5,
                compare_stdout_group: None,
            }],
            outer_timeout: Duration::from_secs(10),
        };
        let result = reconcile_with_policy(&fixture.request(), Some(policy)).unwrap();
        assert!(matches!(
            result,
            ReconciliationDisposition::Terminal(terminal)
                if terminal.kind == TerminalKind::CandidateVerificationFailed
        ));
        assert_eq!(
            git_text(&fixture.repository, &["rev-parse", "HEAD"]),
            fixture.base
        );
    }

    #[test]
    fn meridian_exact_verification_installs_dependencies_inside_its_checkout() {
        assert!(exact_node_dependency_install_required(
            Path::new("/private/tmp/Meridian"),
            &["prisma/migrations/repair/migration.sql".into()],
            "meridian_v1",
        ));
        assert!(!exact_node_dependency_install_required(
            Path::new("/private/tmp/SomeOtherRepository"),
            &["src/lib.rs".into()],
            "meridian_v1",
        ));
        assert!(exact_node_dependency_install_required(
            Path::new("/private/tmp/E.E.V.E.E"),
            &["apps/desktop/ui/package-lock.json".into()],
            "eevee_v1",
        ));
    }

    #[test]
    fn meridian_offline_prisma_engines_are_checksum_verified_and_seeded() {
        use sha2::{Digest, Sha256};

        let temporary = tempfile::tempdir().unwrap();
        let package_root = temporary.path().join("checkout");
        let version = "c2990dca591cba766e3b7ef5d9e8a84796e47ab7";
        let engines_version = package_root.join("node_modules/@prisma/engines-version");
        let engines = package_root.join("node_modules/@prisma/engines");
        fs::create_dir_all(&engines_version).unwrap();
        fs::create_dir_all(&engines).unwrap();
        fs::write(
            engines_version.join("package.json"),
            format!(r#"{{"prisma":{{"enginesVersion":"{version}"}}}}"#),
        )
        .unwrap();
        let cache = temporary
            .path()
            .join("cache")
            .join(version)
            .join("darwin-arm64");
        fs::create_dir_all(&cache).unwrap();
        for (source_name, checksum_name, bytes) in [
            (
                "schema-engine",
                "schema-engine.sha256",
                b"schema".as_slice(),
            ),
            (
                "libquery-engine",
                "libquery-engine.sha256",
                b"query".as_slice(),
            ),
        ] {
            fs::write(cache.join(source_name), bytes).unwrap();
            fs::write(
                cache.join(checksum_name),
                format!("{:x}", Sha256::digest(bytes)),
            )
            .unwrap();
        }

        prepare_offline_meridian_prisma_engines_from_cache(
            &package_root,
            &temporary.path().join("cache"),
        )
        .unwrap();

        assert_eq!(
            fs::read(engines.join("schema-engine-darwin-arm64")).unwrap(),
            b"schema"
        );
        assert_eq!(
            fs::read(engines.join("libquery_engine-darwin-arm64.dylib.node")).unwrap(),
            b"query"
        );
    }

    #[test]
    fn meridian_exact_verification_uses_a_private_writable_home() {
        let fixture = fixture();
        let checkout = fixture.repository.canonicalize().unwrap();
        let scratch = checkout.join(".eevee-host-verification-tmp");
        fs::create_dir(&scratch).unwrap();
        let marker = scratch.join("prisma-cache-marker");
        let engines = checkout.join("node_modules/@prisma/engines");
        let schema_engine = engines.join("schema-engine-darwin-arm64");
        let query_engine = engines.join("libquery_engine-darwin-arm64.dylib.node");
        let policy = VerificationPolicy {
            id: "meridian_v1".into(),
            steps: vec![VerificationStep {
                cwd: path_string(&checkout).unwrap(),
                argv: vec![
                    "/bin/sh".into(),
                    "-c".into(),
                    format!(
                        "test \"$HOME\" = \"$TMPDIR\" && test \"$PRISMA_SCHEMA_ENGINE_BINARY\" = {} && test \"$PRISMA_QUERY_ENGINE_LIBRARY\" = {} && : > {}",
                        schema_engine.display(),
                        query_engine.display(),
                        marker.display()
                    ),
                ],
                timeout_seconds: 5,
                compare_stdout_group: None,
            }],
            outer_timeout: Duration::from_secs(10),
        };
        let profile = verification_sandbox_profile(
            &checkout,
            &git_common_directory(&checkout).unwrap(),
            &checkout,
            &[],
            &policy,
            None,
        )
        .unwrap();
        let run = run_verification(
            &policy,
            &VerificationSandbox {
                profile,
                scratch,
                meridian_database_url: None,
            },
        )
        .unwrap();
        assert!(run.passed, "{:?}", run.evidence);
        assert!(marker.is_file());
    }

    #[test]
    fn meridian_database_handoff_accepts_only_private_loopback_dotenv() {
        let temporary = tempfile::tempdir().unwrap();
        let repository = temporary.path().join("Meridian");
        fs::create_dir(&repository).unwrap();
        let dotenv = repository.join(".env");
        fs::write(
            &dotenv,
            "DATABASE_URL=postgresql://local-user:private-value@127.0.0.1:55432/meridian\nIGNORED=value\n",
        )
        .unwrap();
        private(&dotenv, 0o600);

        let database = meridian_verification_database(&repository, "meridian_v1")
            .unwrap()
            .unwrap();
        assert_eq!(database.port, 55_432);
        assert!(database.url.contains("private-value"));

        fs::write(
            &dotenv,
            "DATABASE_URL=postgresql://user:secret@database.example.com/meridian\n",
        )
        .unwrap();
        let error = match meridian_verification_database(&repository, "meridian_v1") {
            Ok(_) => panic!("a remote database endpoint was accepted"),
            Err(error) => error,
        };
        assert_eq!(
            error,
            "Meridian exact verification refuses a non-loopback database endpoint"
        );
        assert!(!error.contains("secret"));
        assert!(!error.contains("database.example.com"));
    }

    #[test]
    fn sandboxed_verifier_cannot_write_through_owner_dependency_link() {
        let fixture = fixture();
        let node_modules = fixture.repository.join("node_modules");
        fs::create_dir(&node_modules).unwrap();
        let sentinel = node_modules.join("sentinel");
        fs::write(&sentinel, "keep\n").unwrap();
        let root = fixture
            .repository
            .canonicalize()
            .unwrap()
            .display()
            .to_string();
        let policy = VerificationPolicy {
            id: "meridian_v1".into(),
            steps: vec![VerificationStep {
                cwd: root,
                argv: vec![
                    "/bin/sh".into(),
                    "-c".into(),
                    "printf changed > node_modules/sentinel".into(),
                ],
                timeout_seconds: 5,
                compare_stdout_group: None,
            }],
            outer_timeout: Duration::from_secs(10),
        };
        let result = reconcile_with_policy(&fixture.request(), Some(policy)).unwrap();
        assert!(matches!(
            result,
            ReconciliationDisposition::Terminal(terminal)
                if terminal.kind == TerminalKind::CandidateVerificationFailed
        ));
        assert_eq!(fs::read_to_string(&sentinel).unwrap(), "keep\n");
        assert_eq!(
            git_text(&fixture.repository, &["rev-parse", "HEAD"]),
            fixture.base
        );
    }

    #[test]
    fn changed_node_manifest_never_reuses_owner_node_modules() {
        let mut fixture = fixture();
        fs::write(
            fixture.worktree.join("package.json"),
            "{\"scripts\":{\"test\":\"true\"}}\n",
        )
        .unwrap();
        git_test(&fixture.worktree, &["add", "package.json"]);
        git_test(&fixture.worktree, &["commit", "-m", "change dependencies"]);
        fixture.target = git_text(&fixture.worktree, &["rev-parse", "HEAD"]);
        rewrite_candidate_head(&fixture, &fixture.target);
        fs::create_dir(fixture.repository.join("node_modules")).unwrap();
        fs::write(
            fixture.repository.join("node_modules/owner-sentinel"),
            "owner dependency tree\n",
        )
        .unwrap();
        let policy = VerificationPolicy {
            id: "meridian_v1".into(),
            steps: vec![VerificationStep {
                cwd: fixture
                    .repository
                    .canonicalize()
                    .unwrap()
                    .display()
                    .to_string(),
                argv: vec!["/usr/bin/true".into()],
                timeout_seconds: 5,
                compare_stdout_group: None,
            }],
            outer_timeout: Duration::from_secs(10),
        };
        let result = reconcile_with_policy(&fixture.request(), Some(policy)).unwrap();
        assert!(matches!(
            result,
            ReconciliationDisposition::Terminal(terminal)
                if terminal.kind == TerminalKind::CandidateVerificationFailed
        ));
        assert_eq!(
            git_text(&fixture.repository, &["rev-parse", "HEAD"]),
            fixture.base
        );
        assert_eq!(
            fs::read_to_string(fixture.repository.join("node_modules/owner-sentinel")).unwrap(),
            "owner dependency tree\n"
        );
    }

    #[test]
    fn lockfile_consistent_dependency_change_is_prepared_offline_and_integrated() {
        let mut fixture = fixture();
        fs::create_dir_all(fixture.worktree.join("vendor/tiny")).unwrap();
        fs::write(
            fixture.worktree.join("package.json"),
            r#"{"name":"eevee-verifier-fixture","version":"1.0.0","private":true,"dependencies":{"tiny":"file:vendor/tiny"}}
"#,
        )
        .unwrap();
        fs::write(
            fixture.worktree.join("vendor/tiny/package.json"),
            r#"{"name":"tiny","version":"1.0.0"}
"#,
        )
        .unwrap();
        fs::write(
            fixture.worktree.join("package-lock.json"),
            r#"{
  "name": "eevee-verifier-fixture",
  "version": "1.0.0",
  "lockfileVersion": 3,
  "requires": true,
  "packages": {
    "": {
      "name": "eevee-verifier-fixture",
      "version": "1.0.0",
      "dependencies": {"tiny": "file:vendor/tiny"}
    },
    "node_modules/tiny": {"resolved": "vendor/tiny", "link": true},
    "vendor/tiny": {"name": "tiny", "version": "1.0.0"}
  }
}
"#,
        )
        .unwrap();
        git_test(
            &fixture.worktree,
            &[
                "add",
                "package.json",
                "package-lock.json",
                "vendor/tiny/package.json",
            ],
        );
        git_test(
            &fixture.worktree,
            &["commit", "-m", "add lockfile-consistent local dependency"],
        );
        fixture.target = git_text(&fixture.worktree, &["rev-parse", "HEAD"]);
        rewrite_candidate_head(&fixture, &fixture.target);
        fs::create_dir(fixture.repository.join("node_modules")).unwrap();
        fs::write(
            fixture.repository.join("node_modules/owner-sentinel"),
            "keep\n",
        )
        .unwrap();
        let policy = VerificationPolicy {
            id: "meridian_v1".into(),
            steps: vec![VerificationStep {
                cwd: fixture
                    .repository
                    .canonicalize()
                    .unwrap()
                    .display()
                    .to_string(),
                argv: vec![
                    "/bin/sh".into(),
                    "-c".into(),
                    "test -f node_modules/tiny/package.json".into(),
                ],
                timeout_seconds: 5,
                compare_stdout_group: None,
            }],
            outer_timeout: Duration::from_secs(30),
        };

        let result = reconcile_with_policy(&fixture.request(), Some(policy)).unwrap();
        let ReconciliationDisposition::Terminal(terminal) = result else {
            panic!("expected terminal integration");
        };
        let receipt = load_receipt(terminal.receipt_path.as_ref().unwrap()).unwrap();
        assert_eq!(
            terminal.kind,
            TerminalKind::Completed,
            "evidence={:?}",
            receipt.evidence
        );
        assert_eq!(receipt.evidence[0].argv[1], "ci");
        assert!(
            receipt.evidence[0]
                .argv
                .iter()
                .any(|arg| arg == "--offline")
        );
        assert!(
            receipt.evidence[0]
                .argv
                .iter()
                .any(|arg| arg == "--ignore-scripts")
        );
        assert_eq!(
            fs::read_to_string(fixture.repository.join("node_modules/owner-sentinel")).unwrap(),
            "keep\n"
        );
        assert_eq!(
            git_text(&fixture.repository, &["rev-parse", "HEAD"]),
            fixture.target
        );
    }

    #[test]
    fn unavailable_offline_dependency_cache_is_retryable_and_keeps_candidate_on_hold() {
        let mut fixture = fixture();
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let package = format!("eevee-cache-miss-{unique}");
        fs::write(
            fixture.worktree.join("package.json"),
            format!(
                "{{\"name\":\"eevee-verifier-fixture\",\"version\":\"1.0.0\",\"private\":true,\"dependencies\":{{\"{package}\":\"1.0.0\"}}}}\n"
            ),
        )
        .unwrap();
        fs::write(
            fixture.worktree.join("package-lock.json"),
            format!(
                "{{\"name\":\"eevee-verifier-fixture\",\"version\":\"1.0.0\",\"lockfileVersion\":3,\"requires\":true,\"packages\":{{\"\":{{\"name\":\"eevee-verifier-fixture\",\"version\":\"1.0.0\",\"dependencies\":{{\"{package}\":\"1.0.0\"}}}},\"node_modules/{package}\":{{\"version\":\"1.0.0\",\"resolved\":\"https://registry.npmjs.org/{package}/-/{package}-1.0.0.tgz\"}}}}}}\n"
            ),
        )
        .unwrap();
        git_test(
            &fixture.worktree,
            &["add", "package.json", "package-lock.json"],
        );
        git_test(
            &fixture.worktree,
            &["commit", "-m", "add unavailable cached dependency"],
        );
        fixture.target = git_text(&fixture.worktree, &["rev-parse", "HEAD"]);
        rewrite_candidate_head(&fixture, &fixture.target);
        let policy = VerificationPolicy {
            id: "meridian_v1".into(),
            steps: vec![VerificationStep {
                cwd: fixture
                    .repository
                    .canonicalize()
                    .unwrap()
                    .display()
                    .to_string(),
                argv: vec!["/usr/bin/true".into()],
                timeout_seconds: 5,
                compare_stdout_group: None,
            }],
            outer_timeout: Duration::from_secs(30),
        };

        let error = reconcile_with_policy(&fixture.request(), Some(policy)).unwrap_err();
        assert!(
            error.contains("dependency_preparation_retryable"),
            "{error}"
        );
        assert!(error.contains("candidate remains on hold"), "{error}");
        assert_eq!(
            git_text(&fixture.repository, &["rev-parse", "HEAD"]),
            fixture.base
        );
        let receipt = receipt_path(
            &git_common_directory(&fixture.repository).unwrap(),
            &fixture.task_id,
            fixture.handoff.attempt,
            &fixture.handoff.nonce,
        )
        .unwrap();
        assert_eq!(
            load_receipt(&receipt).unwrap().state,
            ReceiptState::Prepared
        );
    }

    #[test]
    fn prepared_receipt_recovers_when_exact_worker_target_already_landed() {
        let fixture = fixture();
        let policy = test_policy(&fixture.repository, true);
        prepare_receipt_for_crash(&fixture, &policy);
        git_test(
            &fixture.repository,
            &[
                "-c",
                "core.hooksPath=/dev/null",
                "merge",
                "--ff-only",
                "--no-edit",
                &fixture.target,
            ],
        );
        git_test(
            &fixture.repository,
            &["worktree", "remove", fixture.worktree.to_str().unwrap()],
        );
        git_test(
            &fixture.repository,
            &[
                "branch",
                "-d",
                "--",
                fixture.worker_ref.strip_prefix("refs/heads/").unwrap(),
            ],
        );
        let result = reconcile_with_policy(&fixture.request(), Some(policy)).unwrap();
        assert!(matches!(
            result,
            ReconciliationDisposition::Terminal(terminal)
                if terminal.kind == TerminalKind::Completed
        ));
    }

    #[test]
    fn prepared_receipt_blocks_owner_advance_that_overlaps_candidate() {
        let fixture = fixture();
        let policy = test_policy(&fixture.repository, true);
        prepare_receipt_for_crash(&fixture, &policy);
        fs::write(fixture.repository.join("feature.txt"), "owner version\n").unwrap();
        git_test(&fixture.repository, &["add", "feature.txt"]);
        git_test(&fixture.repository, &["commit", "-m", "overlap"]);
        let other = git_text(&fixture.repository, &["rev-parse", "HEAD"]);
        let error = reconcile_with_policy(&fixture.request(), Some(policy)).unwrap_err();
        assert!(error.contains("overlaps owner-advanced path"), "{error}");
        assert_eq!(git_text(&fixture.repository, &["rev-parse", "HEAD"]), other);
    }

    #[test]
    fn verified_checkpoint_replays_without_source_worktree_or_branch() {
        let fixture = fixture();
        let policy = test_policy(&fixture.repository, true);
        let path = prepare_receipt_for_crash(&fixture, &policy);
        let mut receipt = load_receipt(&path).unwrap();
        receipt.integration_base_head = Some(fixture.base.clone());
        receipt.integration_head = Some(fixture.target.clone());
        receipt.commit_mappings =
            linear_commit_range(&fixture.repository, &fixture.base, &fixture.target)
                .unwrap()
                .into_iter()
                .map(|source| CommitMapping {
                    integrated: source.clone(),
                    source,
                })
                .collect();
        receipt.state = ReceiptState::Integrated;
        receipt.detail = "verified before simulated source retirement".into();
        write_receipt_atomic(&path, &receipt, false).unwrap();
        git_test(
            &fixture.repository,
            &["worktree", "remove", fixture.worktree.to_str().unwrap()],
        );
        git_test(
            &fixture.repository,
            &["update-ref", "-d", &fixture.worker_ref],
        );

        let result = reconcile_with_policy(&fixture.request(), Some(policy)).unwrap();
        assert!(matches!(
            result,
            ReconciliationDisposition::Terminal(terminal)
                if terminal.kind == TerminalKind::Completed
        ));
        assert_eq!(
            git_text(&fixture.repository, &["rev-parse", "HEAD"]),
            fixture.target
        );
    }

    #[test]
    fn replay_reuses_and_retires_verification_worktree_left_after_creation() {
        let fixture = fixture();
        let policy = test_policy(&fixture.repository, true);
        let path = prepare_receipt_for_crash(&fixture, &policy);
        let mut receipt = load_receipt(&path).unwrap();
        prepare_integration_target(&fixture.repository, &path, &mut receipt, 8_000).unwrap();
        let checkout = PathBuf::from(&receipt.verification_worktree_path);
        let prepared = prepare_or_recover_verification_checkout(
            &fixture.repository,
            &checkout,
            receipt.integration_head.as_deref().unwrap(),
            &policy.id,
        )
        .unwrap();
        assert!(prepared.is_ok());
        let exact = current_owner_state(&checkout).unwrap();
        assert!(
            exact.reference.is_none(),
            "verification checkout is detached"
        );
        assert_eq!(
            exact.head,
            receipt.integration_head.clone().unwrap(),
            "verification checkout is pinned to the exact derived target"
        );
        assert!(
            checkout.exists(),
            "simulated crash leaves registered checkout"
        );

        let result = reconcile_with_policy(&fixture.request(), Some(policy)).unwrap();
        assert!(matches!(
            result,
            ReconciliationDisposition::Terminal(terminal)
                if terminal.kind == TerminalKind::Completed
        ));
        assert!(!checkout.exists());
        assert!(
            list_worktrees(&fixture.repository)
                .unwrap()
                .iter()
                .all(|worktree| worktree.path != checkout)
        );
    }

    #[test]
    fn replay_unwinds_partial_dependency_link_before_verifying() {
        let fixture = fixture();
        let node_modules = fixture.repository.join("node_modules");
        fs::create_dir(&node_modules).unwrap();
        fs::write(node_modules.join("sentinel"), "keep\n").unwrap();
        let policy = VerificationPolicy {
            id: "meridian_v1".into(),
            steps: vec![VerificationStep {
                cwd: fixture
                    .repository
                    .canonicalize()
                    .unwrap()
                    .display()
                    .to_string(),
                argv: vec!["/usr/bin/true".into()],
                timeout_seconds: 5,
                compare_stdout_group: None,
            }],
            outer_timeout: Duration::from_secs(10),
        };
        let path = prepare_receipt_for_crash(&fixture, &policy);
        let mut receipt = load_receipt(&path).unwrap();
        prepare_integration_target(&fixture.repository, &path, &mut receipt, 8_000).unwrap();
        let checkout = PathBuf::from(&receipt.verification_worktree_path);
        prepare_or_recover_verification_checkout(
            &fixture.repository,
            &checkout,
            receipt.integration_head.as_deref().unwrap(),
            &policy.id,
        )
        .unwrap()
        .unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(
            node_modules.canonicalize().unwrap(),
            checkout.join("node_modules"),
        )
        .unwrap();
        fs::create_dir(checkout.join(".eevee-host-verification-tmp")).unwrap();
        fs::write(
            checkout.join(".eevee-host-verification-tmp/partial"),
            "partial",
        )
        .unwrap();

        let result = reconcile_with_policy(&fixture.request(), Some(policy)).unwrap();
        assert!(matches!(
            result,
            ReconciliationDisposition::Terminal(terminal)
                if terminal.kind == TerminalKind::Completed
        ));
        assert!(!checkout.exists());
        assert_eq!(
            fs::read_to_string(node_modules.join("sentinel")).unwrap(),
            "keep\n"
        );
    }

    #[test]
    fn terminal_failure_receipt_replays_and_marks_ledger_without_locator_or_policy() {
        let fixture = fixture();
        let failed = reconcile_with_policy(
            &fixture.request(),
            Some(test_policy(&fixture.repository, false)),
        )
        .unwrap();
        let ReconciliationDisposition::Terminal(failed) = failed else {
            panic!("expected failed terminal receipt");
        };
        assert_eq!(failed.kind, TerminalKind::CandidateVerificationFailed);
        let locator_dir = fixture.completion_dir.join("worktree-locators");
        for entry in fs::read_dir(locator_dir).unwrap() {
            fs::remove_file(entry.unwrap().path()).unwrap();
        }
        let mut terminal_deputy = fixture.deputy.clone();
        terminal_deputy.state = DeputyState::Failed;
        terminal_deputy.worker = None;
        let request = ReconciliationRequest {
            deputy: &terminal_deputy,
            ..fixture.request()
        };
        let replayed = reconcile_with_policy(
            &request,
            Some(VerificationPolicy {
                id: "unavailable_new_policy".into(),
                steps: Vec::new(),
                outer_timeout: Duration::ZERO,
            }),
        )
        .unwrap();
        let ReconciliationDisposition::Terminal(replayed) = replayed else {
            panic!("expected terminal replay");
        };
        assert_eq!(replayed.kind, TerminalKind::CandidateVerificationFailed);
        assert!(!replayed.ledger_already_committed);
        let settlement = replayed.settlement.expect("generic settlement plan");
        mark_ledger_committed(&settlement, 20_000).unwrap();
        let receipt = load_receipt(replayed.receipt_path.as_ref().unwrap()).unwrap();
        assert!(receipt.ledger_committed);
    }

    #[test]
    fn cleanup_completed_receipt_retires_sidecar_without_deleted_worktree_or_branch() {
        let fixture = fixture();
        let policy = test_policy(&fixture.repository, true);
        let result = reconcile_with_policy(&fixture.request(), Some(policy.clone())).unwrap();
        let ReconciliationDisposition::Terminal(terminal) = result else {
            panic!("expected cleanup plan");
        };
        let cleanup = terminal.cleanup.expect("expected cleanup plan");
        mark_ledger_committed(&cleanup.settlement, 10_000).unwrap();
        cleanup_after_ledger_commit(&cleanup, 10_001).unwrap();
        let mut terminal_deputy = fixture.deputy.clone();
        terminal_deputy.state = DeputyState::Finished;
        terminal_deputy.worker = None;
        let request = ReconciliationRequest {
            deputy: &terminal_deputy,
            worker_group_gone: true,
            ..fixture.request()
        };
        let recovered =
            reconcile_with_policy(&request, Some(test_policy(&fixture.repository, false))).unwrap();
        assert!(matches!(
            recovered,
            ReconciliationDisposition::Terminal(terminal)
                if terminal.kind == TerminalKind::Completed
                    && terminal.cleanup.is_none()
                    && terminal.ledger_already_committed
        ));
    }

    #[test]
    fn overlap_is_symmetric_and_casefolded() {
        let candidates = vec!["Src/Feature/file.rs".to_string()];
        assert_eq!(
            first_overlap(&candidates, &["src/feature".into()], true),
            Some(("Src/Feature/file.rs", "src/feature"))
        );
        assert_eq!(
            first_overlap(&["src".into()], &["SRC/child.txt".into()], true),
            Some(("src", "SRC/child.txt"))
        );
        assert!(first_overlap(&candidates, &["src/other".into()], true).is_none());
    }

    fn rewrite_candidate_head(fixture: &Fixture, target: &str) {
        let locator_dir = fixture.completion_dir.join("worktree-locators");
        let path = fs::read_dir(locator_dir)
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        let mut locator: WorktreeLocator =
            serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        locator.worker_head = Some(target.to_string());
        fs::write(&path, serde_json::to_vec(&locator).unwrap()).unwrap();
        private(&path, 0o600);
    }

    fn git_test(repository: &Path, arguments: &[&str]) {
        let status = Command::new("/usr/bin/git")
            .arg("-C")
            .arg(repository)
            .args(arguments)
            .status()
            .unwrap();
        assert!(status.success(), "git {:?} failed", arguments);
    }

    fn git_text(repository: &Path, arguments: &[&str]) -> String {
        let output = Command::new("/usr/bin/git")
            .arg("-C")
            .arg(repository)
            .args(arguments)
            .output()
            .unwrap();
        assert!(output.status.success(), "git {:?} failed", arguments);
        String::from_utf8(output.stdout).unwrap().trim().to_string()
    }

    fn git_status(repository: &Path, arguments: &[&str]) -> bool {
        Command::new("/usr/bin/git")
            .arg("-C")
            .arg(repository)
            .args(arguments)
            .status()
            .unwrap()
            .success()
    }

    fn private(path: &Path, mode: u32) {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
        }
        #[cfg(not(unix))]
        let _ = (path, mode);
    }

    fn dead_pid() -> u32 {
        let child = Command::new("/usr/bin/true").spawn().unwrap();
        let pid = child.id();
        let mut child = child;
        child.wait().unwrap();
        pid
    }

    fn orphan_locator_fixture(
        state: LocatorState,
        wrapper_pid: u32,
        worktree_path: String,
        updated_at_unix_ms: u64,
    ) -> (tempfile::TempDir, PathBuf, PathBuf) {
        let directory = tempfile::tempdir().unwrap();
        let completion_dir = directory.path().join("pending-completions");
        let locator_dir = completion_dir.join("worktree-locators");
        fs::create_dir_all(&locator_dir).unwrap();
        private(&completion_dir, 0o700);
        private(&locator_dir, 0o700);
        let task_id = "deputy-task-deputy-9".to_string();
        let locator = WorktreeLocator {
            schema_version: LOCATOR_SCHEMA_VERSION,
            kind: LOCATOR_KIND.into(),
            task_id: task_id.clone(),
            attempt: 1,
            wrapper_pid,
            nonce: "0123456789abcdef0123456789abcdef".into(),
            repository: "/tmp/nowhere".into(),
            base_head: "0".repeat(40),
            owner_ref: Some("refs/heads/eevee-unbound".into()),
            worktree_name: "eevee-test".into(),
            worktree_path,
            state,
            signal: None,
            worker_ref: None,
            worker_head: None,
            created_at_unix_ms: 1_000,
            updated_at_unix_ms,
        };
        let locator_path = locator_dir.join(format!(
            "{}a1-p{}-{}.json",
            locator_filename_prefix(&task_id),
            wrapper_pid,
            locator.nonce
        ));
        fs::write(&locator_path, serde_json::to_vec(&locator).unwrap()).unwrap();
        private(&locator_path, 0o600);
        (directory, completion_dir, locator_path)
    }

    #[test]
    fn a_prepared_locator_with_dead_wrapper_and_missing_worktree_retires() {
        let (_directory, completion_dir, locator_path) = orphan_locator_fixture(
            LocatorState::Prepared,
            dead_pid(),
            "/tmp/eevee-test-worktree-that-never-existed".into(),
            1_000,
        );
        let now = 1_000 + DEAD_LOCATOR_GRACE_MS;
        let retired = retire_dead_orphan_locators(&completion_dir, now).unwrap();
        assert_eq!(retired.len(), 1, "{retired:?}");
        assert!(!locator_path.exists());
        // With the corpse gone the fail-closed hold has nothing to hold.
        assert_eq!(
            orphan_locator_hold(&completion_dir, "deputy-task-deputy-9", None).unwrap(),
            None
        );
    }

    #[test]
    fn a_locator_whose_worktree_still_exists_is_never_retired() {
        let existing = tempfile::tempdir().unwrap();
        let (_directory, completion_dir, locator_path) = orphan_locator_fixture(
            LocatorState::PreservedCandidate,
            dead_pid(),
            existing.path().display().to_string(),
            1_000,
        );
        let now = 1_000 + DEAD_LOCATOR_GRACE_MS * 10;
        let retired = retire_dead_orphan_locators(&completion_dir, now).unwrap();
        assert!(retired.is_empty(), "{retired:?}");
        assert!(locator_path.exists());
    }

    #[test]
    fn a_live_wrapper_or_a_fresh_record_keeps_its_locator() {
        // Live wrapper: this test process itself.
        let (_directory, completion_dir, locator_path) = orphan_locator_fixture(
            LocatorState::Prepared,
            std::process::id(),
            "/tmp/eevee-test-worktree-that-never-existed".into(),
            1_000,
        );
        let now = 1_000 + DEAD_LOCATOR_GRACE_MS * 10;
        assert!(
            retire_dead_orphan_locators(&completion_dir, now)
                .unwrap()
                .is_empty()
        );
        assert!(locator_path.exists());

        // Fresh record: dead wrapper, gone worktree, but inside the grace.
        let (_directory2, completion_dir2, locator_path2) = orphan_locator_fixture(
            LocatorState::Prepared,
            dead_pid(),
            "/tmp/eevee-test-worktree-that-never-existed".into(),
            5_000,
        );
        let now = 5_000 + DEAD_LOCATOR_GRACE_MS - 1;
        assert!(
            retire_dead_orphan_locators(&completion_dir2, now)
                .unwrap()
                .is_empty()
        );
        assert!(locator_path2.exists());
    }
}
