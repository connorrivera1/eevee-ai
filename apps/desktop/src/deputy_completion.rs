//! Durable handoff between a deputy worker and Eevee's runtime ledger.
//!
//! The worker's stdout belongs to the desktop process that spawned it.  That
//! makes stdout an answer transport only while that exact process is alive; a
//! PID surviving a restart does not reattach the pipe.  The completion
//! envelope in this module is therefore written before the worker exits and is
//! the source replayed before orphan settlement on the next start.

use eevee_actions::AgentTaskStatus;
use eevee_runtime::deputy::Worker;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

const LEGACY_SCHEMA_VERSION: u8 = 1;
const WORKTREE_SCHEMA_VERSION: u8 = 2;
const FILE_PREFIX: &str = "completion-";
const FILE_SUFFIX: &str = ".json";
/// The prefix new durable task ids carry.
///
/// It reaches the owner: the wrapper names its worktree branches after the
/// task id, so `deputy-task-*` put the banned word into `git branch` output
/// and into anything that reported a branch back to him.
const TASK_PREFIX: &str = "agent-task-";

/// What task ids were called before 2026-08-07.
///
/// Every completion sidecar, worktree locator and staging receipt already on
/// disk carries it, and an in-flight worker is still writing one. Read both,
/// write only the new one.
const LEGACY_TASK_PREFIX: &str = "deputy-task-";
const MAX_ENVELOPE_BYTES: u64 = 2 * 1024 * 1024;
const PROCESS_START_TOLERANCE_SECONDS: u64 = 5;
const TERMINATION_POLL_MS: u64 = 20;
const TERMINATION_MAX_POLLS: usize = 101;
static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CompletionEnvelope {
    pub schema_version: u8,
    pub task_id: String,
    pub finished_at_unix_ms: u64,
    pub status: AgentTaskStatus,
    pub summary: Option<String>,
    pub output: Option<String>,
    #[serde(default)]
    pub artifacts: Vec<String>,
    pub error: Option<String>,
    /// A transport-authored, typed pointer to one isolated Git candidate.
    ///
    /// Version-one envelopes did not have this field. They remain valid as
    /// answer transport, but artifact/output strings in them are never parsed
    /// as worktree instructions. Automatic reconciliation begins only at a
    /// version-two envelope carrying this exact object.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree_handoff: Option<WorktreeHandoff>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum OriginalWorkerStatus {
    Completed,
    Blocked,
    Failed,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WorktreeHandoff {
    pub attempt: u32,
    pub nonce: String,
    pub original_status: OriginalWorkerStatus,
    pub engine_exit_code: i32,
}

impl CompletionEnvelope {
    pub(crate) fn new(
        task_id: String,
        finished_at_unix_ms: u64,
        status: AgentTaskStatus,
        summary: Option<String>,
        output: Option<String>,
        artifacts: Vec<String>,
        error: Option<String>,
    ) -> Result<Self, String> {
        let envelope = Self {
            schema_version: LEGACY_SCHEMA_VERSION,
            task_id,
            finished_at_unix_ms,
            status,
            summary,
            output,
            artifacts,
            error,
            worktree_handoff: None,
        };
        envelope.validate()?;
        Ok(envelope)
    }

    /// Convert a successful worker answer into the typed blocked handoff the
    /// host reconciler consumes. The answer is retained as evidence, but the
    /// ledger cannot call it complete until the exact isolated commit passes
    /// host verification and integration.
    pub(crate) fn awaiting_worktree_reconciliation(
        mut self,
        handoff: WorktreeHandoff,
    ) -> Result<Self, String> {
        if self.status != AgentTaskStatus::Completed {
            return Err("only a completed worker can request worktree reconciliation".into());
        }
        self.schema_version = WORKTREE_SCHEMA_VERSION;
        self.status = AgentTaskStatus::Blocked;
        self.error = Some(format!(
            "{}: isolated commit awaits host verification",
            eevee_runtime::deputy::ISOLATED_WORKTREE_RECONCILIATION_REQUIRED
        ));
        self.worktree_handoff = Some(handoff);
        self.validate()?;
        Ok(self)
    }

    pub(crate) fn job_id(&self) -> Result<&str, String> {
        job_id_from_task_id(&self.task_id)
    }

    fn validate(&self) -> Result<(), String> {
        if !matches!(
            self.schema_version,
            LEGACY_SCHEMA_VERSION | WORKTREE_SCHEMA_VERSION
        ) {
            return Err(format!(
                "unsupported completion schema version {}",
                self.schema_version
            ));
        }
        if self.schema_version == LEGACY_SCHEMA_VERSION && self.worktree_handoff.is_some() {
            return Err("a legacy completion cannot carry a worktree handoff".into());
        }
        if let Some(handoff) = &self.worktree_handoff {
            if self.schema_version != WORKTREE_SCHEMA_VERSION {
                return Err("a worktree handoff requires completion schema version 2".into());
            }
            if handoff.attempt == 0 {
                return Err("a worktree handoff attempt must be positive".into());
            }
            if handoff.nonce.len() != 32
                || !handoff
                    .nonce
                    .bytes()
                    .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
            {
                return Err("a worktree handoff nonce must be 32 lowercase hex characters".into());
            }
            if handoff.original_status != OriginalWorkerStatus::Completed
                || handoff.engine_exit_code != 0
            {
                return Err(
                    "only a clean, successful worker may request worktree reconciliation".into(),
                );
            }
            if self.status != AgentTaskStatus::Blocked {
                return Err("a worktree handoff must remain blocked until reconciliation".into());
            }
        }
        let _ = self.job_id()?;
        let has_answer = self
            .output
            .as_deref()
            .is_some_and(|value| !value.trim().is_empty())
            || self
                .summary
                .as_deref()
                .is_some_and(|value| !value.trim().is_empty());
        let has_error = self
            .error
            .as_deref()
            .is_some_and(|value| !value.trim().is_empty());
        match self.status {
            AgentTaskStatus::Completed if !has_answer || self.error.is_some() => Err(
                "a completed deputy envelope needs an answer and cannot contain an error".into(),
            ),
            AgentTaskStatus::Completed => Ok(()),
            AgentTaskStatus::Blocked
            | AgentTaskStatus::Failed
            | AgentTaskStatus::Cancelled
            | AgentTaskStatus::TimedOut
                if !has_error =>
            {
                Err("a non-completed deputy envelope needs a non-empty error".into())
            }
            _ => Ok(()),
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct StagedCompletion {
    pub path: PathBuf,
    pub envelope: CompletionEnvelope,
}

#[derive(Debug, Default)]
pub(crate) struct CompletionScan {
    pub valid: Vec<StagedCompletion>,
    /// Any recognizable sidecar protects its job from a guessed worker-death
    /// transition, even when its contents are malformed.  Corruption is not
    /// evidence that the worker failed.
    pub protected_job_ids: HashSet<String>,
    pub malformed: Vec<(PathBuf, String)>,
}

pub(crate) fn completion_directory(data_dir: &Path) -> PathBuf {
    data_dir.join("agents").join("pending-completions")
}

pub(crate) fn completion_path(directory: &Path, task_id: &str) -> Result<PathBuf, String> {
    let _ = job_id_from_task_id(task_id)?;
    Ok(directory.join(format!(
        "{FILE_PREFIX}{}{FILE_SUFFIX}",
        hex_encode(task_id.as_bytes())
    )))
}

pub(crate) fn stage(directory: &Path, envelope: &CompletionEnvelope) -> Result<PathBuf, String> {
    envelope.validate()?;
    prepare_directory(directory)?;
    let destination = completion_path(directory, &envelope.task_id)?;
    if destination.exists() {
        let existing = load(&destination)?;
        if existing == *envelope {
            return Ok(destination);
        }
        return Err("a different completion envelope is already staged for this task".into());
    }

    let payload = serde_json::to_vec(envelope)
        .map_err(|error| format!("could not encode completion envelope: {error}"))?;
    if payload.len() as u64 > MAX_ENVELOPE_BYTES {
        return Err("completion envelope exceeds the durable handoff limit".into());
    }
    let sequence = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let temporary = directory.join(format!(".completion-{}-{sequence}.tmp", std::process::id()));
    let write_result = (|| -> Result<(), String> {
        let mut options = OpenOptions::new();
        options.create_new(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options
            .open(&temporary)
            .map_err(|error| format!("could not create completion staging file: {error}"))?;
        file.write_all(&payload)
            .map_err(|error| format!("could not write completion staging file: {error}"))?;
        file.write_all(b"\n")
            .map_err(|error| format!("could not finish completion staging file: {error}"))?;
        file.sync_all()
            .map_err(|error| format!("could not sync completion staging file: {error}"))?;
        fs::hard_link(&temporary, &destination).map_err(|error| {
            if error.kind() == std::io::ErrorKind::AlreadyExists {
                "a completion envelope is already staged for this task".to_string()
            } else {
                format!("could not publish completion staging file: {error}")
            }
        })?;
        fs::remove_file(&temporary)
            .map_err(|error| format!("could not retire completion staging file: {error}"))?;
        sync_directory(directory)?;
        Ok(())
    })();
    if write_result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    write_result?;
    Ok(destination)
}

pub(crate) fn scan(directory: &Path) -> CompletionScan {
    let mut scan = CompletionScan::default();
    if !directory.exists() {
        return scan;
    }
    if let Err(error) = prepare_directory(directory) {
        scan.malformed.push((directory.to_path_buf(), error));
        return scan;
    }
    let entries = match fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) => {
            scan.malformed.push((
                directory.to_path_buf(),
                format!("could not list completion sidecars: {error}"),
            ));
            return scan;
        }
    };
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) => {
                scan.malformed.push((
                    directory.to_path_buf(),
                    format!("could not inspect a completion sidecar: {error}"),
                ));
                continue;
            }
        };
        let path = entry.path();
        let Some(task_id) = task_id_from_filename(&path) else {
            continue;
        };
        let Ok(job_id) = job_id_from_task_id(&task_id) else {
            scan.malformed.push((
                path,
                "completion filename contains an invalid task id".into(),
            ));
            continue;
        };
        scan.protected_job_ids.insert(job_id.to_string());
        match load(&path) {
            Ok(envelope) if envelope.task_id == task_id => {
                scan.valid.push(StagedCompletion { path, envelope });
            }
            Ok(_) => scan.malformed.push((
                path,
                "completion filename and envelope task id do not match".into(),
            )),
            Err(error) => scan.malformed.push((path, error)),
        }
    }
    scan
}

pub(crate) fn load_for_task(
    directory: &Path,
    task_id: &str,
) -> Result<Option<StagedCompletion>, String> {
    let path = completion_path(directory, task_id)?;
    if !path.exists() {
        return Ok(None);
    }
    let envelope = load(&path)?;
    if envelope.task_id != task_id {
        return Err("completion filename and envelope task id do not match".into());
    }
    Ok(Some(StagedCompletion { path, envelope }))
}

pub(crate) fn remove_committed(path: &Path) -> Result<(), String> {
    let Some(directory) = path.parent() else {
        return Err("completion sidecar has no parent directory".into());
    };
    match fs::remove_file(path) {
        Ok(()) => sync_directory(directory),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(format!(
            "could not remove committed completion sidecar: {error}"
        )),
    }
}

fn load(path: &Path) -> Result<CompletionEnvelope, String> {
    let metadata = fs::symlink_metadata(path)
        .map_err(|error| format!("could not inspect completion sidecar: {error}"))?;
    if !metadata.file_type().is_file() {
        return Err("completion sidecar is not a regular file".into());
    }
    if metadata.len() > MAX_ENVELOPE_BYTES {
        return Err("completion sidecar exceeds the durable handoff limit".into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        if metadata.mode() & 0o077 != 0 {
            fs::set_permissions(path, fs::Permissions::from_mode(0o600))
                .map_err(|error| format!("could not restrict completion sidecar: {error}"))?;
        }
    }
    let payload =
        fs::read(path).map_err(|error| format!("could not read completion sidecar: {error}"))?;
    let envelope: CompletionEnvelope = serde_json::from_slice(&payload)
        .map_err(|error| format!("completion sidecar is malformed: {error}"))?;
    envelope.validate()?;
    Ok(envelope)
}

fn prepare_directory(directory: &Path) -> Result<(), String> {
    fs::create_dir_all(directory)
        .map_err(|error| format!("could not create completion directory: {error}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(directory, fs::Permissions::from_mode(0o700))
            .map_err(|error| format!("could not restrict completion directory: {error}"))?;
    }
    Ok(())
}

fn sync_directory(directory: &Path) -> Result<(), String> {
    File::open(directory)
        .and_then(|file| file.sync_all())
        .map_err(|error| format!("could not sync completion directory: {error}"))
}

fn job_id_from_task_id(task_id: &str) -> Result<&str, String> {
    let job_id = task_id
        .strip_prefix(TASK_PREFIX)
        .or_else(|| task_id.strip_prefix(LEGACY_TASK_PREFIX))
        .ok_or_else(|| "completion task id is not an agent task".to_string())?;
    if job_id.is_empty()
        || job_id.len() > 200
        || !job_id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
    {
        return Err("completion task id contains an unsafe deputy id".into());
    }
    Ok(job_id)
}

fn task_id_from_filename(path: &Path) -> Option<String> {
    let name = path.file_name()?.to_str()?;
    let encoded = name.strip_prefix(FILE_PREFIX)?.strip_suffix(FILE_SUFFIX)?;
    String::from_utf8(hex_decode(encoded)?).ok()
}

fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut encoded = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        encoded.push(HEX[(byte >> 4) as usize] as char);
        encoded.push(HEX[(byte & 0x0f) as usize] as char);
    }
    encoded
}

fn hex_decode(encoded: &str) -> Option<Vec<u8>> {
    if encoded.is_empty() || !encoded.len().is_multiple_of(2) {
        return None;
    }
    encoded
        .as_bytes()
        .chunks_exact(2)
        .map(|pair| {
            let high = hex_value(pair[0])?;
            let low = hex_value(pair[1])?;
            Some((high << 4) | low)
        })
        .collect()
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct ProcessRow {
    pid: u32,
    pgid: u32,
    elapsed_seconds: u64,
    command: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum WorkerGroupInspection {
    Gone,
    Verified,
    Unverified,
}

pub(crate) fn inspect_worker_group(worker: Worker, now_unix_ms: u64) -> WorkerGroupInspection {
    let output = match std::process::Command::new("/bin/ps")
        .args(["-axo", "pid=,pgid=,etime=,command="])
        .output()
    {
        Ok(output) if output.status.success() => output,
        _ => return WorkerGroupInspection::Unverified,
    };
    inspect_worker_group_rows(worker, now_unix_ms, &parse_process_rows(&output.stdout))
}

pub(crate) fn terminate_verified_worker_group(worker: Worker) -> Result<(), String> {
    #[cfg(unix)]
    {
        let process_group = i32::try_from(worker.pid)
            .map_err(|_| "verified deputy process-group id is out of range".to_string())?;
        let result = unsafe { libc::kill(-process_group, libc::SIGKILL) };
        if result != 0 {
            let error = std::io::Error::last_os_error();
            if error.raw_os_error() != Some(libc::ESRCH) {
                return Err(format!(
                    "could not terminate verified deputy process group: {error}"
                ));
            }
        }
        wait_for_group_gone_with(
            TERMINATION_MAX_POLLS,
            || process_group_is_gone(process_group),
            || std::thread::sleep(std::time::Duration::from_millis(TERMINATION_POLL_MS)),
        )
    }
    #[cfg(not(unix))]
    {
        let _ = worker;
        Err("verified deputy process-group termination is unavailable on this platform".into())
    }
}

#[cfg(unix)]
fn process_group_is_gone(process_group: i32) -> Result<bool, String> {
    let result = unsafe { libc::kill(-process_group, 0) };
    if result == 0 {
        return Ok(false);
    }
    let error = std::io::Error::last_os_error();
    match error.raw_os_error() {
        Some(libc::ESRCH) => Ok(true),
        // The group exists but this process cannot signal it. Treating EPERM
        // as gone would permit a duplicate writer at exactly the safety
        // boundary this wait exists to enforce.
        Some(libc::EPERM) => Ok(false),
        _ => Err(format!(
            "could not verify deputy process-group termination: {error}"
        )),
    }
}

/// Which signal a cancel escalation sends to a worker's process group.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum WorkerSignal {
    /// The polite ask. `script/eevee-claude-agent` traps TERM and settles its
    /// worktree locator before exiting, so a TERM-stopped worker leaves no
    /// stranded `prepared` records for the reconciliation sweeps to hold.
    Term,
    /// The escalation. Cannot be trapped and therefore cannot be refused —
    /// only unobserved, which is why every kill is followed by a wait.
    Kill,
}

/// Send one signal to the exact process group a worker was spawned as.
///
/// ESRCH is success rather than an error: the group already being gone is the
/// outcome every caller is trying to reach. EPERM and everything else are
/// errors, because a group this process cannot signal is not a group it can
/// claim to have stopped.
pub(crate) fn signal_worker_group(worker_pid: u32, signal: WorkerSignal) -> Result<(), String> {
    #[cfg(unix)]
    {
        let process_group = i32::try_from(worker_pid)
            .ok()
            .filter(|pid| *pid > 0)
            .ok_or_else(|| "worker process-group id is out of range".to_string())?;
        let signal = match signal {
            WorkerSignal::Term => libc::SIGTERM,
            WorkerSignal::Kill => libc::SIGKILL,
        };
        // SAFETY: the child is made leader of a fresh process group before
        // spawn, and a negative PID targets only that group.
        let result = unsafe { libc::kill(-process_group, signal) };
        if result != 0 {
            let error = std::io::Error::last_os_error();
            if error.raw_os_error() != Some(libc::ESRCH) {
                return Err(format!(
                    "could not signal the worker process group: {error}"
                ));
            }
        }
        Ok(())
    }
    #[cfg(not(unix))]
    {
        let _ = (worker_pid, signal);
        Err("worker process-group signalling is unavailable on this platform".into())
    }
}

/// Whether the worker's process group has no members left.
pub(crate) fn worker_group_is_gone(worker_pid: u32) -> Result<bool, String> {
    #[cfg(unix)]
    {
        let process_group = i32::try_from(worker_pid)
            .ok()
            .filter(|pid| *pid > 0)
            .ok_or_else(|| "worker process-group id is out of range".to_string())?;
        process_group_is_gone(process_group)
    }
    #[cfg(not(unix))]
    {
        let _ = worker_pid;
        Err("worker process-group inspection is unavailable on this platform".into())
    }
}

/// Whether anything still holds this exact pid — `kill(pid, 0)` semantics.
///
/// Absence is the only side this can prove. ESRCH means no process on the
/// machine has that pid right now, so a worker recorded under it cannot still
/// be running. Presence proves nothing about identity — the pid may have been
/// reused — and is answered "not gone", which fails toward keeping the job
/// honestly running rather than falsely cancelled.
pub(crate) fn worker_process_is_gone(pid: u32) -> Result<bool, String> {
    #[cfg(unix)]
    {
        let pid = i32::try_from(pid)
            .ok()
            .filter(|pid| *pid > 0)
            .ok_or_else(|| "worker pid is out of range".to_string())?;
        let result = unsafe { libc::kill(pid, 0) };
        if result == 0 {
            return Ok(false);
        }
        let error = std::io::Error::last_os_error();
        match error.raw_os_error() {
            Some(libc::ESRCH) => Ok(true),
            Some(libc::EPERM) => Ok(false),
            _ => Err(format!("could not verify the worker process: {error}")),
        }
    }
    #[cfg(not(unix))]
    {
        let _ = pid;
        Err("worker process inspection is unavailable on this platform".into())
    }
}

fn wait_for_group_gone_with(
    max_polls: usize,
    mut gone: impl FnMut() -> Result<bool, String>,
    mut pause: impl FnMut(),
) -> Result<(), String> {
    for poll in 0..max_polls {
        if gone()? {
            return Ok(());
        }
        if poll + 1 < max_polls {
            pause();
        }
    }
    Err("verified deputy process group did not exit before the restart deadline".into())
}

fn inspect_worker_group_rows(
    worker: Worker,
    now_unix_ms: u64,
    rows: &[ProcessRow],
) -> WorkerGroupInspection {
    let Some(leader) = rows.iter().find(|row| row.pid == worker.pid) else {
        // The shell leader can exit while a Claude/tool child remains in the
        // same process group. Calling that group gone would start a duplicate
        // writer beside it. Without the recognizable leader and matching start
        // time, the only safe answer is unverified.
        return if rows.iter().any(|row| row.pgid == worker.pid) {
            WorkerGroupInspection::Unverified
        } else {
            WorkerGroupInspection::Gone
        };
    };
    let recorded_age = now_unix_ms.saturating_sub(worker.started_at_unix_ms) / 1_000;
    let recognizable = leader
        .command
        .to_ascii_lowercase()
        .contains("eevee-claude-agent");
    if leader.pgid != worker.pid
        || leader.elapsed_seconds.abs_diff(recorded_age) > PROCESS_START_TOLERANCE_SECONDS
        || !recognizable
    {
        return WorkerGroupInspection::Unverified;
    }
    WorkerGroupInspection::Verified
}

fn parse_process_rows(bytes: &[u8]) -> Vec<ProcessRow> {
    String::from_utf8_lossy(bytes)
        .lines()
        .filter_map(|line| {
            let mut parts = line.split_whitespace();
            let pid = parts.next()?.parse().ok()?;
            let pgid = parts.next()?.parse().ok()?;
            let elapsed_seconds = parse_elapsed(parts.next()?)?;
            let command = parts.collect::<Vec<_>>().join(" ");
            Some(ProcessRow {
                pid,
                pgid,
                elapsed_seconds,
                command,
            })
        })
        .collect()
}

fn parse_elapsed(text: &str) -> Option<u64> {
    let (days, clock) = match text.trim().split_once('-') {
        Some((days, clock)) => (days.parse::<u64>().ok()?, clock),
        None => (0, text.trim()),
    };
    let mut total = days * 86_400;
    let mut parts = clock.split(':').collect::<Vec<_>>();
    if parts.is_empty() || parts.len() > 3 {
        return None;
    }
    parts.reverse();
    for (index, part) in parts.into_iter().enumerate() {
        total = total.checked_add(part.parse::<u64>().ok()? * 60_u64.pow(index as u32))?;
    }
    Some(total)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn completed(task_id: &str) -> CompletionEnvelope {
        CompletionEnvelope::new(
            task_id.into(),
            2_000,
            AgentTaskStatus::Completed,
            Some("done".into()),
            Some("verified".into()),
            Vec::new(),
            None,
        )
        .unwrap()
    }

    #[test]
    fn legacy_artifact_text_is_answer_only_and_never_a_typed_handoff() {
        let envelope: CompletionEnvelope = serde_json::from_value(serde_json::json!({
            "schema_version": 1,
            "task_id": "deputy-task-deputy-legacy",
            "finished_at_unix_ms": 2_000,
            "status": "blocked",
            "summary": "worktree preserved",
            "output": "Preserved worktree: /tmp/untrusted",
            "artifacts": ["/tmp/untrusted"],
            "error": "isolated_worktree_reconciliation_required"
        }))
        .unwrap();
        envelope.validate().unwrap();
        assert!(envelope.worktree_handoff.is_none());
    }

    #[test]
    fn version_two_null_handoff_is_a_normal_completion() {
        let envelope: CompletionEnvelope = serde_json::from_value(serde_json::json!({
            "schema_version": 2,
            "task_id": "deputy-task-deputy-v2-answer",
            "finished_at_unix_ms": 2_000,
            "status": "completed",
            "summary": "done",
            "output": "verified",
            "artifacts": [],
            "error": null,
            "worktree_handoff": null
        }))
        .unwrap();
        envelope.validate().unwrap();
    }

    #[test]
    fn only_exact_successful_v2_handoff_is_eligible() {
        let value = serde_json::json!({
            "schema_version": 2,
            "task_id": "deputy-task-deputy-v2-candidate",
            "finished_at_unix_ms": 2_000,
            "status": "blocked",
            "summary": "integration pending",
            "output": "candidate prepared",
            "artifacts": [],
            "error": "isolated_worktree_reconciliation_required",
            "worktree_handoff": {
                "attempt": 1,
                "nonce": "0123456789abcdef0123456789abcdef",
                "original_status": "completed",
                "engine_exit_code": 0
            }
        });
        let envelope: CompletionEnvelope = serde_json::from_value(value.clone()).unwrap();
        envelope.validate().unwrap();

        let mut failed = value;
        failed["worktree_handoff"]["engine_exit_code"] = serde_json::json!(1);
        let failed: CompletionEnvelope = serde_json::from_value(failed).unwrap();
        assert!(failed.validate().is_err());
    }

    #[test]
    fn successful_answer_waits_for_typed_worktree_reconciliation() {
        let envelope = completed("deputy-task-deputy-v2-host");
        let pending = envelope
            .awaiting_worktree_reconciliation(WorktreeHandoff {
                attempt: 1,
                nonce: "0123456789abcdef0123456789abcdef".into(),
                original_status: OriginalWorkerStatus::Completed,
                engine_exit_code: 0,
            })
            .unwrap();
        assert_eq!(pending.schema_version, WORKTREE_SCHEMA_VERSION);
        assert_eq!(pending.status, AgentTaskStatus::Blocked);
        assert_eq!(pending.output.as_deref(), Some("verified"));
        assert!(pending.error.as_deref().is_some_and(|error| {
            error.contains(eevee_runtime::deputy::ISOLATED_WORKTREE_RECONCILIATION_REQUIRED)
        }));
        pending.validate().unwrap();
    }

    #[test]
    fn stage_is_atomic_private_and_round_trips() {
        let directory = tempfile::tempdir().unwrap();
        let staging = directory.path().join("pending");
        let envelope = completed("deputy-task-deputy-7");

        let path = stage(&staging, &envelope).unwrap();
        let scan = scan(&staging);

        assert_eq!(scan.valid.len(), 1);
        assert_eq!(scan.valid[0].envelope, envelope);
        assert!(scan.protected_job_ids.contains("deputy-7"));
        assert!(scan.malformed.is_empty());
        assert_eq!(
            path.file_name().unwrap().to_str().unwrap(),
            "completion-6465707574792d7461736b2d6465707574792d37.json"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&staging).unwrap().permissions().mode() & 0o777,
                0o700
            );
            assert_eq!(
                fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
    }

    #[test]
    fn malformed_sidecar_stays_visible_and_protects_its_job() {
        let directory = tempfile::tempdir().unwrap();
        let staging = directory.path().join("pending");
        prepare_directory(&staging).unwrap();
        let path = completion_path(&staging, "deputy-task-deputy-8").unwrap();
        fs::write(&path, b"not json").unwrap();

        let scan = scan(&staging);

        assert!(scan.valid.is_empty());
        assert_eq!(scan.malformed.len(), 1);
        assert!(scan.protected_job_ids.contains("deputy-8"));
        assert!(
            path.exists(),
            "malformed evidence must never be deleted silently"
        );
    }

    #[test]
    fn a_second_completion_cannot_replace_the_first() {
        let directory = tempfile::tempdir().unwrap();
        let staging = directory.path().join("pending");
        let first = completed("deputy-task-deputy-9");
        let mut second = first.clone();
        second.output = Some("different".into());

        let path = stage(&staging, &first).unwrap();
        assert!(stage(&staging, &second).is_err());

        assert_eq!(load(&path).unwrap(), first);
    }

    #[test]
    fn unrelated_reused_process_group_is_never_verified_for_termination() {
        let worker = Worker {
            pid: 4242,
            started_at_unix_ms: 900_000,
        };
        let unrelated = vec![ProcessRow {
            pid: 4242,
            pgid: 4242,
            elapsed_seconds: 100,
            command: "/Applications/Notes.app/Contents/MacOS/Notes".into(),
        }];

        assert_eq!(
            inspect_worker_group_rows(worker, 1_000_000, &unrelated),
            WorkerGroupInspection::Unverified
        );
    }

    #[test]
    fn matching_worker_leader_is_verified() {
        let worker = Worker {
            pid: 4242,
            started_at_unix_ms: 900_000,
        };
        let rows = vec![ProcessRow {
            pid: 4242,
            pgid: 4242,
            elapsed_seconds: 100,
            command: "/bin/bash /opt/eevee/script/eevee-claude-agent --oneshot redacted".into(),
        }];

        assert_eq!(
            inspect_worker_group_rows(worker, 1_000_000, &rows),
            WorkerGroupInspection::Verified
        );
    }

    #[test]
    fn leaderless_group_with_a_claude_child_is_not_called_gone() {
        let worker = Worker {
            pid: 4242,
            started_at_unix_ms: 900_000,
        };
        let rows = vec![ProcessRow {
            pid: 4243,
            pgid: 4242,
            elapsed_seconds: 100,
            command: "/Users/owner/.local/bin/claude -p redacted".into(),
        }];

        assert_eq!(
            inspect_worker_group_rows(worker, 1_000_000, &rows),
            WorkerGroupInspection::Unverified
        );
    }

    #[test]
    fn successful_signal_is_not_success_until_the_group_is_observed_gone() {
        let mut probes = vec![false, false, true].into_iter();
        let mut pauses = 0;

        wait_for_group_gone_with(3, || Ok(probes.next().unwrap()), || pauses += 1).unwrap();

        assert_eq!(pauses, 2);
    }

    #[test]
    fn a_group_still_present_at_the_deadline_blocks_redispatch() {
        let result = wait_for_group_gone_with(3, || Ok(false), || {});

        assert!(result.is_err());
    }
}
