//! Durable owner-facing repair lifecycle projection and acknowledgement.
//!
//! This module deliberately keeps two concepts separate:
//! - a deputy finishing its patch work, and
//! - the host proving that the repair is deployed and the original action ran.
//!
//! The output is bounded structured data.  Natural-language rendering belongs
//! at the final owner-facing boundary so model wording cannot alter lifecycle
//! truth.

use crate::repair_orchestrator::{
    OriginalInvocationReplayState, RepairBlocker, RepairRecord, RepairState,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

const CURSOR_SCHEMA_VERSION: u8 = 2;
const CURSOR_FILE_NAME: &str = "repair-notice-cursor.json";
const CURSOR_LOCK_FILE_NAME: &str = ".repair-notice-cursor.lock";
const MAX_CURSOR_BYTES: u64 = 4 * 1024 * 1024;
const MAX_ACKNOWLEDGED_REPAIRS: usize = 16_384;
const MAX_REPAIR_ID_BYTES: usize = 200;
const MAX_OWNER_TOOL_ID_BYTES: usize = 160;
const MAX_OWNER_FAILURE_CODE_BYTES: usize = 128;
const MAX_OWNER_FAILURE_MESSAGE_BYTES: usize = 768;
const MAX_REPAIR_STATUS_SPEECH_CHARACTERS: usize = 480;
static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);

/// Stable identity for one owner-visible generation of a repair.
#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RepairNoticeKey {
    pub repair_id: String,
    pub generation: u32,
}

impl RepairNoticeKey {
    pub(crate) fn from_record(record: &RepairRecord) -> Self {
        Self {
            repair_id: record.repair_id.clone(),
            generation: record.generation,
        }
    }

    fn validate(&self) -> Result<(), String> {
        validate_repair_id(&self.repair_id)
    }
}

/// Owner-relevant truth derived from the durable host repair record.
///
/// `OriginalActionCompleted` is intentionally possible only for an explicit
/// successful replay.  A repair with no replay is deployed, but it does not
/// prove that the failed original action happened.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum RepairOwnerStatus {
    Ready,
    Running,
    RetryWaiting,
    PatchVerified,
    Blocked { blocker: RepairBlocker },
    Exhausted,
    DeployedWithoutOriginalReplay,
    DeployedOriginalReplayPending,
    OriginalActionCompleted,
    DeployedOriginalReplayFailed,
}

impl RepairOwnerStatus {
    /// Whether this generation is a lifecycle milestone that should be
    /// delivered to the owner.  Ordinary progress remains available to UI
    /// surfaces without creating repetitive proactive speech.
    pub(crate) fn is_report_worthy(self) -> bool {
        matches!(
            self,
            Self::PatchVerified
                | Self::Blocked { .. }
                | Self::Exhausted
                | Self::DeployedWithoutOriginalReplay
                | Self::DeployedOriginalReplayPending
                | Self::OriginalActionCompleted
                | Self::DeployedOriginalReplayFailed
        )
    }

    #[cfg(test)]
    pub(crate) fn repair_is_deployed(self) -> bool {
        matches!(
            self,
            Self::DeployedWithoutOriginalReplay
                | Self::DeployedOriginalReplayPending
                | Self::OriginalActionCompleted
                | Self::DeployedOriginalReplayFailed
        )
    }

    #[cfg(test)]
    pub(crate) fn original_action_completed(self) -> bool {
        matches!(self, Self::OriginalActionCompleted)
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum RepairOwnerAttention {
    None,
    Informational,
    ActionRequired,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RepairOwnerFailure {
    pub code: String,
    pub code_truncated: bool,
    pub message: String,
    pub message_truncated: bool,
}

/// Bounded data for deterministic UI/speech rendering.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RepairOwnerBrief {
    pub key: RepairNoticeKey,
    pub updated_at_unix_ms: u64,
    pub tool_id: String,
    pub tool_id_truncated: bool,
    pub status: RepairOwnerStatus,
    pub attention: RepairOwnerAttention,
    pub current_failure: Option<RepairOwnerFailure>,
}

pub(crate) fn owner_status(record: &RepairRecord) -> RepairOwnerStatus {
    match &record.state {
        RepairState::Ready { .. } => RepairOwnerStatus::Ready,
        RepairState::Running { .. } => RepairOwnerStatus::Running,
        RepairState::RetryWaiting { .. } => RepairOwnerStatus::RetryWaiting,
        RepairState::PatchVerified { .. } => RepairOwnerStatus::PatchVerified,
        RepairState::Blocked { blocker, .. } => RepairOwnerStatus::Blocked { blocker: *blocker },
        RepairState::Exhausted { .. } => RepairOwnerStatus::Exhausted,
        RepairState::Resolved {
            original_replay, ..
        } => match original_replay {
            OriginalInvocationReplayState::NotApplicable => {
                RepairOwnerStatus::DeployedWithoutOriginalReplay
            }
            OriginalInvocationReplayState::Pending => {
                RepairOwnerStatus::DeployedOriginalReplayPending
            }
            OriginalInvocationReplayState::Succeeded { .. } => {
                RepairOwnerStatus::OriginalActionCompleted
            }
            OriginalInvocationReplayState::Failed { .. } => {
                RepairOwnerStatus::DeployedOriginalReplayFailed
            }
        },
    }
}

pub(crate) fn owner_brief(record: &RepairRecord) -> RepairOwnerBrief {
    let status = owner_status(record);
    let (tool_id, tool_id_truncated) =
        bounded_text(&record.trigger.tool_id, MAX_OWNER_TOOL_ID_BYTES);
    let current_failure = state_failure(&record.state).map(|(code, message)| {
        let (code, code_truncated) = bounded_text(code, MAX_OWNER_FAILURE_CODE_BYTES);
        let (message, message_truncated) = bounded_text(message, MAX_OWNER_FAILURE_MESSAGE_BYTES);
        RepairOwnerFailure {
            code,
            code_truncated,
            message,
            message_truncated,
        }
    });
    let attention = match status {
        RepairOwnerStatus::Blocked { blocker } if blocker.requires_owner() => {
            RepairOwnerAttention::ActionRequired
        }
        RepairOwnerStatus::Blocked { .. }
        | RepairOwnerStatus::Exhausted
        | RepairOwnerStatus::DeployedOriginalReplayFailed => RepairOwnerAttention::Informational,
        _ => RepairOwnerAttention::None,
    };

    RepairOwnerBrief {
        key: RepairNoticeKey::from_record(record),
        updated_at_unix_ms: record.updated_at_unix_ms,
        tool_id,
        tool_id_truncated,
        status,
        attention,
        current_failure,
    }
}

/// Turn lifecycle truth into a compact instruction for the conversational
/// model.  The model still chooses the sentence; these facts prevent it from
/// turning "the patch passed" into "the problem is fixed".
pub(crate) fn speech_instruction(brief: &RepairOwnerBrief) -> String {
    let failure = brief
        .current_failure
        .as_ref()
        .map(|failure| {
            let (message, _) = bounded_text(&failure.message, 120);
            format!(" — {message}")
        })
        .unwrap_or_default();
    // Facts he could say out loud, not audit rows.
    //
    // These read "the recorded checkpoint was queued; no repair run or
    // completed original action was recorded" and similar, and the sentence
    // under them told her to report exactly that. A model handed clotted
    // nominalisations — checkpoint, original action, verified deployment —
    // says them back, which is most of why a status she owes him in six words
    // arrived as a paragraph. Same facts, said the way a person says them.
    let truth = match brief.status {
        RepairOwnerStatus::Ready => "it is queued and has not run yet".to_string(),
        RepairOwnerStatus::Running => "it is still running and nothing is fixed yet".to_string(),
        RepairOwnerStatus::RetryWaiting => {
            format!("an attempt failed and it is trying again{failure}")
        }
        RepairOwnerStatus::PatchVerified => {
            "the fix passed its checks but is not installed yet".to_string()
        }
        RepairOwnerStatus::Blocked { blocker } => {
            format!("it is stopped on {}{failure}", blocker_label(blocker))
        }
        RepairOwnerStatus::Exhausted => {
            format!("it ran out of attempts and never landed{failure}")
        }
        RepairOwnerStatus::DeployedWithoutOriginalReplay => {
            "the fix is installed, but what he asked for was never retried".to_string()
        }
        RepairOwnerStatus::DeployedOriginalReplayPending => {
            "the fix is installed and what he asked for has not been retried yet".to_string()
        }
        RepairOwnerStatus::OriginalActionCompleted => {
            "the fix is installed and what he asked for worked".to_string()
        }
        RepairOwnerStatus::DeployedOriginalReplayFailed => {
            format!("the fix is installed, but what he asked for failed again{failure}")
        }
    };
    let instruction = format!(
        "One short sentence, out loud, no preamble. About {}: {truth}. Say only this; claim no later stage.",
        brief.tool_id
    );
    debug_assert!(instruction.chars().count() <= MAX_REPAIR_STATUS_SPEECH_CHARACTERS);
    instruction
}

fn blocker_label(blocker: RepairBlocker) -> &'static str {
    match blocker {
        RepairBlocker::Credentials => "missing credentials",
        RepairBlocker::Permission => "missing permission",
        RepairBlocker::SigningIdentity => "the missing signing identity",
        RepairBlocker::PolicyOrApproval => "a policy or approval boundary",
        RepairBlocker::InvalidInput => "invalid input",
        RepairBlocker::RequestCancelled => "the cancelled request",
        RepairBlocker::UnsafeOriginalReplay => "an unsafe original-action replay",
        RepairBlocker::IndependentBootstrapUnavailable => "the unavailable independent repair lane",
        RepairBlocker::DeploymentVerificationUnavailable => "unavailable deployment verification",
    }
}

fn state_failure(state: &RepairState) -> Option<(&str, &str)> {
    match state {
        RepairState::RetryWaiting {
            failure_code,
            failure_message,
            ..
        }
        | RepairState::Blocked {
            failure_code,
            failure_message,
            ..
        }
        | RepairState::Exhausted {
            failure_code,
            failure_message,
            ..
        } => Some((failure_code, failure_message)),
        RepairState::Resolved {
            original_replay:
                OriginalInvocationReplayState::Failed {
                    failure_code,
                    failure_message,
                    ..
                },
            ..
        } => Some((failure_code, failure_message)),
        _ => None,
    }
}

/// A bounded per-repair high-water cursor for generations the owner received.
/// Generations are linear within one repair, so receiving N retires older
/// checkpoints while N+1 remains pending. A delayed acknowledgement for an
/// older generation cannot reopen a newer one or consume a future one.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RepairNoticeCursor {
    schema_version: u8,
    acknowledged: BTreeMap<String, u32>,
}

impl Default for RepairNoticeCursor {
    fn default() -> Self {
        Self {
            schema_version: CURSOR_SCHEMA_VERSION,
            acknowledged: BTreeMap::new(),
        }
    }
}

impl RepairNoticeCursor {
    pub(crate) fn is_acknowledged(&self, key: &RepairNoticeKey) -> bool {
        self.acknowledged
            .get(&key.repair_id)
            .is_some_and(|generation| *generation >= key.generation)
    }

    fn acknowledge(&mut self, key: RepairNoticeKey) -> Result<(), String> {
        key.validate()?;
        if let Some(generation) = self.acknowledged.get_mut(&key.repair_id) {
            *generation = (*generation).max(key.generation);
            return Ok(());
        }
        if self.acknowledged.len() >= MAX_ACKNOWLEDGED_REPAIRS {
            return Err("repair notice cursor exceeds its entry bound".into());
        }
        self.acknowledged.insert(key.repair_id, key.generation);
        Ok(())
    }

    fn validate(&self) -> Result<(), String> {
        if self.schema_version != CURSOR_SCHEMA_VERSION {
            return Err(format!(
                "unsupported repair notice cursor schema version {}",
                self.schema_version
            ));
        }
        if self.acknowledged.len() > MAX_ACKNOWLEDGED_REPAIRS {
            return Err("repair notice cursor exceeds its entry bound".into());
        }
        for repair_id in self.acknowledged.keys() {
            validate_repair_id(repair_id)?;
        }
        Ok(())
    }
}

/// Select the oldest unacknowledged report-worthy state among the current
/// generation of every repair represented in `records`.
///
/// Callers may pass an unfiltered sidecar snapshot.  If duplicate generations
/// are present, only the highest generation for each repair is eligible, so a
/// stale patch milestone cannot be reported after the same repair moved on.
pub(crate) fn next_pending_notice(
    records: &[RepairRecord],
    cursor: &RepairNoticeCursor,
) -> Option<RepairOwnerBrief> {
    let mut current_by_repair: BTreeMap<&str, &RepairRecord> = BTreeMap::new();
    for record in records {
        match current_by_repair.get(record.repair_id.as_str()) {
            Some(existing)
                if existing.generation > record.generation
                    || (existing.generation == record.generation
                        && existing.updated_at_unix_ms >= record.updated_at_unix_ms) => {}
            _ => {
                current_by_repair.insert(record.repair_id.as_str(), record);
            }
        }
    }

    current_by_repair
        .into_values()
        .filter(|record| owner_status(record).is_report_worthy())
        .filter(|record| !cursor.is_acknowledged(&RepairNoticeKey::from_record(record)))
        .min_by(|left, right| {
            left.updated_at_unix_ms
                .cmp(&right.updated_at_unix_ms)
                .then_with(|| left.observed_at_unix_ms.cmp(&right.observed_at_unix_ms))
                .then_with(|| left.repair_id.cmp(&right.repair_id))
                .then_with(|| left.generation.cmp(&right.generation))
        })
        .map(owner_brief)
}

/// Load the cursor without creating state.  A missing directory or cursor is a
/// valid empty cursor, which ensures a generation-zero repair is not skipped on
/// first launch.
pub(crate) fn load_notice_cursor(directory: &Path) -> Result<RepairNoticeCursor, String> {
    match fs::symlink_metadata(directory) {
        Ok(metadata) => require_private_directory_metadata(&metadata)?,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(RepairNoticeCursor::default());
        }
        Err(error) => {
            return Err(format!(
                "could not inspect repair notice directory: {error}"
            ));
        }
    }
    load_notice_cursor_from_existing_directory(directory)
}

/// Durably acknowledge exactly one `(repair_id, generation)` after the owner
/// has actually received it.  The returned cursor is the post-write value and
/// can replace a caller's in-memory snapshot.
pub(crate) fn acknowledge_notice(
    directory: &Path,
    key: &RepairNoticeKey,
) -> Result<RepairNoticeCursor, String> {
    key.validate()?;
    prepare_private_directory(directory)?;
    let _lock = CursorLock::acquire(directory)?;
    let mut cursor = load_notice_cursor_from_existing_directory(directory)?;
    cursor.acknowledge(key.clone())?;
    write_cursor_atomic(directory, &cursor)?;
    Ok(cursor)
}

fn load_notice_cursor_from_existing_directory(
    directory: &Path,
) -> Result<RepairNoticeCursor, String> {
    let path = cursor_path(directory);
    let path_metadata = match fs::symlink_metadata(&path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(RepairNoticeCursor::default());
        }
        Err(error) => return Err(format!("could not inspect repair notice cursor: {error}")),
    };
    let path_metadata = tighten_readable_cursor(&path, path_metadata)?;
    require_private_regular_file_metadata(
        &path_metadata,
        MAX_CURSOR_BYTES,
        "repair notice cursor",
    )?;

    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC);
    }
    let file = options
        .open(&path)
        .map_err(|error| format!("could not open repair notice cursor: {error}"))?;
    let opened_metadata = file
        .metadata()
        .map_err(|error| format!("could not inspect open repair notice cursor: {error}"))?;
    require_private_regular_file_metadata(
        &opened_metadata,
        MAX_CURSOR_BYTES,
        "repair notice cursor",
    )?;
    require_same_file(&path_metadata, &opened_metadata, "repair notice cursor")?;

    let mut payload = Vec::with_capacity(opened_metadata.len() as usize);
    file.take(MAX_CURSOR_BYTES + 1)
        .read_to_end(&mut payload)
        .map_err(|error| format!("could not read repair notice cursor: {error}"))?;
    if payload.len() as u64 > MAX_CURSOR_BYTES {
        return Err("repair notice cursor exceeds its byte bound".into());
    }
    // Content that cannot be understood is treated as "nothing acknowledged",
    // not as a reason to refuse.
    //
    // The two failures are not symmetric. A cursor we cannot read might make
    // her repeat a notice he has already seen. Refusing to load one stops
    // every repair notice reaching him AT ALL, and stops it silently and
    // permanently — which is the exact harm the module header calls a broken
    // promise he has no way to notice.
    //
    // Both happened here, in sequence, on 2026-08-07. First "cursor is
    // malformed: invalid type: sequence, expected a map" — a v1 cursor, whose
    // `acknowledged` was a list, against v2, where it is a per-repair
    // high-water map. Then, once that was hand-repaired into the v2 shape but
    // left carrying `"schema_version": 1`, "unsupported repair notice cursor
    // schema version 1". Between them they held every repair notice for the
    // better part of a day, logged every two minutes and delivered never.
    //
    // The security checks above deliberately keep failing closed: an
    // unreadable cursor is stale, but a cursor someone else could have written
    // is a different claim entirely and none of it is trustworthy.
    let cursor = serde_json::from_slice::<RepairNoticeCursor>(&payload)
        .map_err(|error| format!("malformed: {error}"))
        .and_then(|cursor| cursor.validate().map(|()| cursor));
    match cursor {
        Ok(cursor) => Ok(cursor),
        Err(reason) => {
            eprintln!(
                "[repair-notice] starting from an empty cursor because the stored one is unusable \
                 ({reason}); a notice he has already seen may repeat once"
            );
            Ok(RepairNoticeCursor::default())
        }
    }
}

/// Re-privatise a cursor that something else left readable.
///
/// This file is only ever written by [`write_cursor_atomic`], at `0o600`. On
/// 2026-08-07 it was nonetheless found at `0o644`, and every repair notice had
/// been held for hours behind "repair notice cursor is not private", logged
/// every two minutes and reaching the owner never. The likely author is one of
/// her own deputies: they run as him with a full shell, the file had just been
/// repaired from an earlier malformed state, and an ordinary write creates
/// `0o644` under the default umask.
///
/// Refusing was right; refusing *forever* was not. One stray write should not
/// permanently disable the channel that tells him his repairs landed, so a file
/// that is merely readable is tightened and used.
///
/// The narrow condition is what makes that safe. Ownership is still required,
/// and group/other WRITE bits are still fatal — a file anyone could have
/// written may carry content nobody vouched for, and no chmod fixes that. A
/// file only the owner can write says exactly what the owner last put in it;
/// the wider read bit leaked it, and leaking it again by refusing to look is
/// not a defence.
fn tighten_readable_cursor(path: &Path, metadata: fs::Metadata) -> Result<fs::Metadata, String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let mode = metadata.mode();
        let readable_only = mode & 0o077 != 0 && mode & 0o022 == 0;
        if !metadata.file_type().is_file() || !readable_only {
            return Ok(metadata);
        }
        // Ownership first: tightening a file belonging to someone else is not
        // ours to do, and `require_private_regular_file_metadata` will refuse
        // it a moment later anyway.
        require_current_owner(&metadata, "repair notice cursor")?;
        fs::set_permissions(path, fs::Permissions::from_mode(0o600))
            .map_err(|error| format!("could not re-privatise repair notice cursor: {error}"))?;
        fs::symlink_metadata(path).map_err(|error| {
            format!("could not re-inspect repair notice cursor after tightening: {error}")
        })
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        Ok(metadata)
    }
}

fn cursor_path(directory: &Path) -> PathBuf {
    directory.join(CURSOR_FILE_NAME)
}

fn prepare_private_directory(directory: &Path) -> Result<(), String> {
    match fs::symlink_metadata(directory) {
        Ok(metadata) => return require_private_directory_metadata(&metadata),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => {
            return Err(format!(
                "could not inspect repair notice directory: {error}"
            ));
        }
    }

    fs::create_dir_all(directory)
        .map_err(|error| format!("could not create repair notice directory: {error}"))?;
    let metadata = fs::symlink_metadata(directory)
        .map_err(|error| format!("could not inspect repair notice directory: {error}"))?;
    if metadata.file_type().is_symlink() || !metadata.file_type().is_dir() {
        return Err("repair notice directory is not a real directory".into());
    }
    require_current_owner(&metadata, "repair notice directory")?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(directory, fs::Permissions::from_mode(0o700))
            .map_err(|error| format!("could not restrict repair notice directory: {error}"))?;
    }
    let restricted = fs::symlink_metadata(directory)
        .map_err(|error| format!("could not re-inspect repair notice directory: {error}"))?;
    require_private_directory_metadata(&restricted)
}

fn require_private_directory_metadata(metadata: &fs::Metadata) -> Result<(), String> {
    if metadata.file_type().is_symlink() || !metadata.file_type().is_dir() {
        return Err("repair notice directory is not a real directory".into());
    }
    require_current_owner(metadata, "repair notice directory")?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if metadata.mode() & 0o077 != 0 {
            return Err("repair notice directory is not private".into());
        }
    }
    Ok(())
}

fn require_private_regular_file_metadata(
    metadata: &fs::Metadata,
    maximum: u64,
    label: &str,
) -> Result<(), String> {
    if metadata.file_type().is_symlink() || !metadata.file_type().is_file() {
        return Err(format!("{label} is not a regular file"));
    }
    if metadata.len() > maximum {
        return Err(format!("{label} exceeds its byte bound"));
    }
    require_current_owner(metadata, label)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if metadata.mode() & 0o077 != 0 {
            return Err(format!("{label} is not private"));
        }
        if metadata.nlink() != 1 {
            return Err(format!("{label} has an unsafe hard-link count"));
        }
    }
    Ok(())
}

fn require_current_owner(metadata: &fs::Metadata, label: &str) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let effective_uid = unsafe { libc::geteuid() };
        if metadata.uid() != effective_uid {
            return Err(format!("{label} is not owned by the current user"));
        }
    }
    #[cfg(not(unix))]
    let _ = (metadata, label);
    Ok(())
}

fn require_same_file(
    path_metadata: &fs::Metadata,
    opened_metadata: &fs::Metadata,
    label: &str,
) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if path_metadata.dev() != opened_metadata.dev()
            || path_metadata.ino() != opened_metadata.ino()
        {
            return Err(format!("{label} changed while it was being opened"));
        }
    }
    #[cfg(not(unix))]
    let _ = (path_metadata, opened_metadata, label);
    Ok(())
}

fn write_cursor_atomic(directory: &Path, cursor: &RepairNoticeCursor) -> Result<(), String> {
    cursor.validate()?;
    let mut payload = serde_json::to_vec(cursor)
        .map_err(|error| format!("could not encode repair notice cursor: {error}"))?;
    payload.push(b'\n');
    if payload.len() as u64 > MAX_CURSOR_BYTES {
        return Err("repair notice cursor exceeds its byte bound".into());
    }

    let sequence = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let temporary = directory.join(format!(
        ".repair-notice-cursor-write-{}-{sequence}.tmp",
        std::process::id()
    ));
    let destination = cursor_path(directory);
    let result = (|| -> Result<(), String> {
        let mut options = OpenOptions::new();
        options.create_new(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options
                .mode(0o600)
                .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC);
        }
        let mut file = options
            .open(&temporary)
            .map_err(|error| format!("could not create repair notice staging file: {error}"))?;
        file.write_all(&payload)
            .map_err(|error| format!("could not write repair notice staging file: {error}"))?;
        file.sync_all()
            .map_err(|error| format!("could not sync repair notice staging file: {error}"))?;
        fs::rename(&temporary, &destination).map_err(|error| {
            format!("could not atomically replace repair notice cursor: {error}")
        })?;
        sync_directory(directory)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

fn sync_directory(directory: &Path) -> Result<(), String> {
    File::open(directory)
        .and_then(|file| file.sync_all())
        .map_err(|error| format!("could not sync repair notice directory: {error}"))
}

struct CursorLock {
    file: File,
}

impl CursorLock {
    fn acquire(directory: &Path) -> Result<Self, String> {
        let path = directory.join(CURSOR_LOCK_FILE_NAME);
        #[cfg(unix)]
        {
            use std::os::fd::AsRawFd;
            use std::os::unix::fs::OpenOptionsExt;

            let mut options = OpenOptions::new();
            options
                .read(true)
                .write(true)
                .create(true)
                .mode(0o600)
                .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC);
            let file = options
                .open(&path)
                .map_err(|error| format!("could not open repair notice cursor lock: {error}"))?;
            let metadata = file
                .metadata()
                .map_err(|error| format!("could not inspect repair notice cursor lock: {error}"))?;
            require_private_regular_file_metadata(&metadata, 0, "repair notice cursor lock")?;
            let result = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
            if result != 0 {
                let error = std::io::Error::last_os_error();
                let raw = error.raw_os_error();
                if raw == Some(libc::EWOULDBLOCK) || raw == Some(libc::EAGAIN) {
                    return Err("repair notice cursor is locked by another writer".into());
                }
                return Err(format!("could not lock repair notice cursor: {error}"));
            }
            Ok(Self { file })
        }
        #[cfg(not(unix))]
        {
            let _ = path;
            Err("repair notice cursor locking is unavailable on this platform".into())
        }
    }
}

impl Drop for CursorLock {
    fn drop(&mut self) {
        #[cfg(unix)]
        unsafe {
            use std::os::fd::AsRawFd;
            libc::flock(self.file.as_raw_fd(), libc::LOCK_UN);
        }
    }
}

fn validate_repair_id(value: &str) -> Result<(), String> {
    if value.is_empty()
        || value.len() > MAX_REPAIR_ID_BYTES
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
    {
        return Err(format!(
            "repair notice id must be 1-{MAX_REPAIR_ID_BYTES} safe ASCII identifier characters"
        ));
    }
    Ok(())
}

fn bounded_text(value: &str, maximum: usize) -> (String, bool) {
    if value.len() <= maximum {
        return (value.to_owned(), false);
    }
    let mut end = maximum;
    while !value.is_char_boundary(end) {
        end -= 1;
    }
    (value[..end].to_owned(), true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::repair_orchestrator::{
        FailureDisposition, RepairFailureEvidence, RepairLane, RepairTrigger,
    };
    use serde_json::json;

    fn state_record(
        repair_id: &str,
        generation: u32,
        updated_at_unix_ms: u64,
        state: RepairState,
    ) -> RepairRecord {
        let failure = RepairFailureEvidence::system(
            "original_failure",
            "the original operation failed",
            true,
            FailureDisposition::Repairable,
        )
        .unwrap();
        let trigger = RepairTrigger::from_system_failure("test.tool", json!({}), failure).unwrap();
        let mut record = RepairRecord::observe(repair_id, trigger, 1).unwrap();
        record.generation = generation;
        record.updated_at_unix_ms = updated_at_unix_ms;
        record.state = state;
        record
    }

    fn patch_verified(repair_id: &str, generation: u32, updated: u64) -> RepairRecord {
        state_record(
            repair_id,
            generation,
            updated,
            RepairState::PatchVerified {
                lane: RepairLane::Worker,
                attempt: 1,
                job_id: format!("job-{repair_id}"),
                expected_head: "0123456789abcdef".into(),
                verification_receipt_id: format!("verify-{repair_id}"),
                verified_at_unix_ms: updated,
            },
        )
    }

    fn resolved(
        repair_id: &str,
        generation: u32,
        updated: u64,
        original_replay: OriginalInvocationReplayState,
    ) -> RepairRecord {
        state_record(
            repair_id,
            generation,
            updated,
            RepairState::Resolved {
                lane: RepairLane::Worker,
                attempt: 1,
                job_id: format!("job-{repair_id}"),
                expected_head: "0123456789abcdef".into(),
                deployment_receipt_id: format!("deploy-{repair_id}"),
                resolved_at_unix_ms: updated,
                original_replay,
            },
        )
    }

    #[test]
    fn owner_status_never_calls_patch_or_pending_replay_complete() {
        let patch = patch_verified("patch", 1, 10);
        let pending = resolved("pending", 2, 20, OriginalInvocationReplayState::Pending);

        assert_eq!(owner_status(&patch), RepairOwnerStatus::PatchVerified);
        assert_eq!(
            owner_status(&pending),
            RepairOwnerStatus::DeployedOriginalReplayPending
        );
        assert!(!owner_status(&patch).original_action_completed());
        assert!(!owner_status(&pending).original_action_completed());
        assert!(!owner_status(&patch).repair_is_deployed());
        assert!(owner_status(&pending).repair_is_deployed());
    }

    #[test]
    fn owner_status_distinguishes_every_settled_outcome() {
        let blocked = state_record(
            "blocked",
            1,
            10,
            RepairState::Blocked {
                blocker: RepairBlocker::Permission,
                job_id: Some("job-blocked".into()),
                failure_code: "permission_denied".into(),
                failure_message: "Documents access is required".into(),
                blocked_at_unix_ms: 10,
            },
        );
        let exhausted = state_record(
            "exhausted",
            1,
            11,
            RepairState::Exhausted {
                lane: RepairLane::Worker,
                attempts: 3,
                job_id: Some("job-exhausted".into()),
                failure_code: "verification_failed".into(),
                failure_message: "verification failed three times".into(),
                exhausted_at_unix_ms: 11,
            },
        );
        let no_replay = resolved(
            "no-replay",
            1,
            12,
            OriginalInvocationReplayState::NotApplicable,
        );
        let succeeded = resolved(
            "succeeded",
            1,
            13,
            OriginalInvocationReplayState::Succeeded {
                invocation_id: "invocation-succeeded".into(),
                output_sha256: "a".repeat(64),
                replayed_at_unix_ms: 13,
            },
        );
        let failed = resolved(
            "failed",
            1,
            14,
            OriginalInvocationReplayState::Failed {
                invocation_id: "invocation-failed".into(),
                failure_code: "provider_rejected".into(),
                failure_message: "the provider rejected the replay".into(),
                failed_at_unix_ms: 14,
            },
        );

        assert_eq!(
            owner_status(&blocked),
            RepairOwnerStatus::Blocked {
                blocker: RepairBlocker::Permission
            }
        );
        assert_eq!(owner_status(&exhausted), RepairOwnerStatus::Exhausted);
        assert_eq!(
            owner_status(&no_replay),
            RepairOwnerStatus::DeployedWithoutOriginalReplay
        );
        assert_eq!(
            owner_status(&succeeded),
            RepairOwnerStatus::OriginalActionCompleted
        );
        assert_eq!(
            owner_status(&failed),
            RepairOwnerStatus::DeployedOriginalReplayFailed
        );
        assert!(!owner_status(&no_replay).original_action_completed());
        assert!(owner_status(&succeeded).original_action_completed());
        assert!(!owner_status(&failed).original_action_completed());
        assert_eq!(
            owner_brief(&blocked).attention,
            RepairOwnerAttention::ActionRequired
        );
        assert_eq!(
            owner_brief(&failed).attention,
            RepairOwnerAttention::Informational
        );
    }

    #[test]
    fn speech_keeps_patch_deployment_and_original_action_separate() {
        // The three stages stay distinct. Only the words changed: these
        // pinned the audit phrasing ("the patch passed verification; that
        // checkpoint contained no verified deployment or completed original
        // action"), which is what she was being told to say out loud.
        let patch = speech_instruction(&owner_brief(&patch_verified("patch", 1, 10)));
        assert!(patch.contains("passed its checks"));
        assert!(patch.contains("not installed yet"));

        let deployed = speech_instruction(&owner_brief(&resolved(
            "deployed",
            2,
            20,
            OriginalInvocationReplayState::NotApplicable,
        )));
        assert!(deployed.contains("is installed"));
        assert!(deployed.contains("never retried"));

        let completed = speech_instruction(&owner_brief(&resolved(
            "completed",
            3,
            30,
            OriginalInvocationReplayState::Succeeded {
                invocation_id: "invocation-completed".into(),
                output_sha256: "a".repeat(64),
                replayed_at_unix_ms: 30,
            },
        )));
        assert!(completed.contains("is installed and what he asked for worked"));
        assert!(!completed.contains("never retried"));
    }

    #[test]
    fn owner_brief_bounds_untrusted_failure_text_without_splitting_utf8() {
        let mut record = state_record(
            "bounded",
            1,
            10,
            RepairState::Exhausted {
                lane: RepairLane::Worker,
                attempts: 3,
                job_id: None,
                failure_code: "c".repeat(MAX_OWNER_FAILURE_CODE_BYTES + 20),
                failure_message: "🙂".repeat(MAX_OWNER_FAILURE_MESSAGE_BYTES),
                exhausted_at_unix_ms: 10,
            },
        );
        record.trigger.tool_id = "t".repeat(MAX_OWNER_TOOL_ID_BYTES + 20);

        let brief = owner_brief(&record);
        let speech = speech_instruction(&brief);
        let failure = brief.current_failure.unwrap();
        assert!(brief.tool_id.len() <= MAX_OWNER_TOOL_ID_BYTES);
        assert!(brief.tool_id_truncated);
        assert!(failure.code.len() <= MAX_OWNER_FAILURE_CODE_BYTES);
        assert!(failure.code_truncated);
        assert!(failure.message.len() <= MAX_OWNER_FAILURE_MESSAGE_BYTES);
        assert!(failure.message_truncated);
        assert!(failure.message.is_char_boundary(failure.message.len()));
        assert!(speech.chars().count() <= MAX_REPAIR_STATUS_SPEECH_CHARACTERS);
    }

    #[test]
    fn absent_cursor_includes_generation_zero() {
        let temporary = tempfile::tempdir().unwrap();
        let directory = temporary.path().join("not-created");
        let cursor = load_notice_cursor(&directory).unwrap();
        let record = patch_verified("generation-zero", 0, 10);

        let selected = next_pending_notice(&[record], &cursor).unwrap();
        assert_eq!(selected.key.repair_id, "generation-zero");
        assert_eq!(selected.key.generation, 0);
    }

    #[test]
    fn selects_oldest_pending_current_generation_only() {
        let stale_patch = patch_verified("same-repair", 0, 1);
        let current_running = state_record(
            "same-repair",
            1,
            2,
            RepairState::Running {
                lane: RepairLane::Worker,
                attempt: 2,
                job_id: "job-running".into(),
                started_at_unix_ms: 2,
            },
        );
        let oldest_current = patch_verified("oldest", 0, 3);
        let newer_current = patch_verified("newer", 0, 4);
        let cursor = RepairNoticeCursor::default();

        let selected = next_pending_notice(
            &[stale_patch, current_running, newer_current, oldest_current],
            &cursor,
        )
        .unwrap();
        assert_eq!(selected.key.repair_id, "oldest");
    }

    #[test]
    fn cursor_restart_round_trip_and_later_generation_remains_pending() {
        let temporary = tempfile::tempdir().unwrap();
        let directory = temporary.path().join("repair-notices");
        let generation_zero = RepairNoticeKey {
            repair_id: "same-repair".into(),
            generation: 0,
        };
        acknowledge_notice(&directory, &generation_zero).unwrap();

        let after_restart = load_notice_cursor(&directory).unwrap();
        assert!(after_restart.is_acknowledged(&generation_zero));
        assert!(
            next_pending_notice(&[patch_verified("same-repair", 0, 10)], &after_restart).is_none()
        );

        let later = patch_verified("same-repair", 1, 20);
        let selected = next_pending_notice(&[later], &after_restart).unwrap();
        assert_eq!(selected.key.generation, 1);

        acknowledge_notice(&directory, &selected.key).unwrap();
        let second_restart = load_notice_cursor(&directory).unwrap();
        assert!(second_restart.is_acknowledged(&generation_zero));
        assert!(second_restart.is_acknowledged(&selected.key));
    }

    #[test]
    fn delayed_old_acknowledgement_does_not_reopen_a_newer_generation() {
        let temporary = tempfile::tempdir().unwrap();
        let directory = temporary.path().join("repair-notices");
        let old = RepairNoticeKey {
            repair_id: "same-repair".into(),
            generation: 3,
        };
        let new = RepairNoticeKey {
            repair_id: "same-repair".into(),
            generation: 4,
        };

        acknowledge_notice(&directory, &new).unwrap();
        acknowledge_notice(&directory, &old).unwrap();

        let cursor = load_notice_cursor(&directory).unwrap();
        assert!(cursor.is_acknowledged(&old));
        assert!(cursor.is_acknowledged(&new));
        assert!(next_pending_notice(&[patch_verified("same-repair", 4, 20)], &cursor).is_none());
    }

    #[test]
    fn generations_compact_to_one_high_water_entry_per_repair() {
        let mut cursor = RepairNoticeCursor::default();
        for generation in 0..10_000 {
            cursor
                .acknowledge(RepairNoticeKey {
                    repair_id: "long-lived-repair".into(),
                    generation,
                })
                .unwrap();
        }

        assert_eq!(cursor.acknowledged.len(), 1);
        assert_eq!(cursor.acknowledged["long-lived-repair"], 9_999);
        assert!(cursor.is_acknowledged(&RepairNoticeKey {
            repair_id: "long-lived-repair".into(),
            generation: 2,
        }));
        assert!(!cursor.is_acknowledged(&RepairNoticeKey {
            repair_id: "long-lived-repair".into(),
            generation: 10_000,
        }));
    }

    #[cfg(unix)]
    #[test]
    fn cursor_is_private_and_rejects_non_private_or_symlink_files() {
        use std::os::unix::fs::{PermissionsExt, symlink};

        let temporary = tempfile::tempdir().unwrap();
        let directory = temporary.path().join("repair-notices");
        let key = RepairNoticeKey {
            repair_id: "private".into(),
            generation: 0,
        };
        acknowledge_notice(&directory, &key).unwrap();
        let path = cursor_path(&directory);
        assert_eq!(
            fs::metadata(&directory).unwrap().permissions().mode() & 0o777,
            0o700
        );
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );

        // Readable-but-not-writable is repaired rather than refused. On
        // 2026-08-07 a `0o644` cursor held every repair notice for hours,
        // logged every two minutes and reaching him never; the content was
        // still trustworthy because nobody but the owner could have written it.
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(load_notice_cursor(&directory).is_ok());
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600,
            "a readable cursor should have been tightened, not merely tolerated"
        );

        // A cursor anyone could have WRITTEN is still fatal: no chmod makes
        // content nobody vouched for trustworthy.
        fs::set_permissions(&path, fs::Permissions::from_mode(0o666)).unwrap();
        assert!(
            load_notice_cursor(&directory)
                .unwrap_err()
                .contains("not private")
        );
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();

        fs::remove_file(&path).unwrap();
        let target = directory.join("target.json");
        fs::write(&target, b"{}\n").unwrap();
        fs::set_permissions(&target, fs::Permissions::from_mode(0o600)).unwrap();
        symlink(&target, &path).unwrap();
        assert!(
            load_notice_cursor(&directory)
                .unwrap_err()
                .contains("not a regular file")
        );
    }

    #[test]
    fn an_unreadable_cursor_starts_empty_rather_than_silencing_every_notice() {
        // Both shapes his runtime actually produced on 2026-08-07, in order:
        // a v1 cursor whose `acknowledged` is a list, and the hand-repair that
        // fixed the shape but left the old version number. Between them they
        // held every repair notice for most of a day.
        //
        // Repeating a notice he has seen is a cost. Never delivering one is
        // the promise this module exists to keep, so an unusable cursor loses.
        for stored in [
            br#"{"schema_version":1,"acknowledged":["repair-aaaa"]}"#.to_vec(),
            br#"{"schema_version":1,"acknowledged":{"repair-aaaa":6}}"#.to_vec(),
            b"not json at all".to_vec(),
        ] {
            let temporary = tempfile::tempdir().unwrap();
            let directory = temporary.path().join("repair-notices");
            prepare_private_directory(&directory).unwrap();
            let path = cursor_path(&directory);
            fs::write(&path, &stored).unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
            }

            let cursor = load_notice_cursor(&directory).unwrap_or_else(|error| {
                panic!("{error} for {:?}", String::from_utf8_lossy(&stored))
            });
            // Empty: nothing in an unreadable file is evidence that anything
            // was ever acknowledged.
            assert!(
                !cursor.is_acknowledged(&RepairNoticeKey {
                    repair_id: "repair-aaaa".into(),
                    generation: 6,
                }),
                "an unusable cursor must not suppress a notice"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn cursor_rejects_symlink_directory_and_oversized_payload() {
        use std::os::unix::fs::{PermissionsExt, symlink};

        let temporary = tempfile::tempdir().unwrap();
        let real_directory = temporary.path().join("real");
        fs::create_dir(&real_directory).unwrap();
        fs::set_permissions(&real_directory, fs::Permissions::from_mode(0o700)).unwrap();
        let linked_directory = temporary.path().join("linked");
        symlink(&real_directory, &linked_directory).unwrap();
        assert!(
            load_notice_cursor(&linked_directory)
                .unwrap_err()
                .contains("not a real directory")
        );

        let path = cursor_path(&real_directory);
        fs::write(&path, vec![b'x'; MAX_CURSOR_BYTES as usize + 1]).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        assert!(
            load_notice_cursor(&real_directory)
                .unwrap_err()
                .contains("byte bound")
        );
    }
}
