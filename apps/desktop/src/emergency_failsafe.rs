//! Desktop emergency readiness boundary.
//!
//! The state machine lives in `eevee-voice`; this module binds it to facts the
//! installed app can actually establish. There is deliberately no live calling
//! transport here. Until a real-room emergency benchmark calibrates arming and
//! a separately audited emergency route exists, the installed controller stays
//! uncalibrated and cannot progress beyond NORMAL.

use std::fs::OpenOptions;
use std::io::Read;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use eevee_voice::WakeWordDetector;
#[cfg(test)]
use eevee_voice::awareness::AudioSource;
use eevee_voice::awareness::SpeakerClass;
use eevee_voice::emergency::{
    ConfirmationChannel, ConfirmationRequest, ConfirmationResult, EmergencyCalibration,
    EmergencyController, EmergencyEvidence, EmergencyReadiness, EmergencySignalKind,
    EmergencyState, PreparatoryAction, ReadinessLevel, ReadinessReport,
    ReviewedEmergencyCalibrationReceipt, ReviewedEmergencyStressProfileReceipt,
    SpeakerVerification, VerificationProfile,
};
use serde::Serialize;
use sha2::{Digest, Sha256};
use tauri::State;

pub(crate) struct EmergencyFailsafeState {
    controller: Mutex<EmergencyController>,
    calibration_receipt_sha256: Option<String>,
    calibration_issue: Option<String>,
    stress_profile: Option<EmergencyStressProfileBinding>,
    stress_profile_receipt_sha256: Option<String>,
    stress_profile_issue: Option<String>,
    capture_sequence: AtomicU64,
}

impl Default for EmergencyFailsafeState {
    fn default() -> Self {
        match calibration_path().and_then(|path| load_reviewed_calibration(&path)) {
            Ok(loaded) => {
                let stress = stress_profile_path()
                    .and_then(|path| load_reviewed_stress_profile(&path, &loaded.receipt_sha256));
                let (stress_profile, stress_profile_receipt_sha256, stress_profile_issue) =
                    match stress {
                        Ok(loaded) => (Some(loaded.binding), Some(loaded.receipt_sha256), None),
                        Err(issue) => (None, None, Some(issue)),
                    };
                Self {
                    controller: Mutex::new(EmergencyController::calibrated(
                        loaded.calibration,
                        ConfirmationChannel::Spoken,
                    )),
                    calibration_receipt_sha256: Some(loaded.receipt_sha256),
                    calibration_issue: None,
                    stress_profile,
                    stress_profile_receipt_sha256,
                    stress_profile_issue,
                    capture_sequence: AtomicU64::new(1),
                }
            }
            Err(issue) => Self {
                controller: Mutex::new(EmergencyController::uncalibrated()),
                calibration_receipt_sha256: None,
                calibration_issue: Some(issue),
                stress_profile: None,
                stress_profile_receipt_sha256: None,
                stress_profile_issue: Some(
                    "reviewed emergency stress profile requires a reviewed arming calibration"
                        .into(),
                ),
                capture_sequence: AtomicU64::new(1),
            },
        }
    }
}

const MAX_CALIBRATION_RECEIPT_BYTES: u64 = 256 * 1_024;
const MAX_STRESS_PROFILE_RECEIPT_BYTES: u64 = 256 * 1_024;
const MAX_VOICEPRINT_BYTES: u64 = 4 * 1_024 * 1_024;
const MAX_SOURCE_CALIBRATION_BYTES: u64 = 2 * 1_024 * 1_024;

struct LoadedCalibration {
    calibration: EmergencyCalibration,
    receipt_sha256: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct EmergencyStressProfileBinding {
    voiceprint_sha256: String,
    emergency_calibration_sha256: String,
    source_calibration_sha256: String,
}

struct LoadedStressProfile {
    binding: EmergencyStressProfileBinding,
    receipt_sha256: String,
}

fn support_path(file_name: &str, unavailable: &str) -> Result<PathBuf, String> {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .ok_or_else(|| unavailable.to_string())?;
    Ok(home
        .join("Library/Application Support/com.eevee.desktop")
        .join(file_name))
}

fn calibration_path() -> Result<PathBuf, String> {
    support_path(
        "emergency-calibration.reviewed.json",
        "reviewed emergency calibration is unavailable",
    )
}

fn stress_profile_path() -> Result<PathBuf, String> {
    support_path(
        "emergency-stress-profile.reviewed.json",
        "reviewed emergency stress profile is unavailable",
    )
}

fn voiceprint_path() -> Result<PathBuf, String> {
    support_path("voiceprint.json", "Connor voiceprint is unavailable")
}

fn source_calibration_path() -> Result<PathBuf, String> {
    support_path(
        "voice-source-calibration.reviewed.json",
        "reviewed voice source calibration is unavailable",
    )
}

fn read_owner_safe(path: &Path, maximum_bytes: u64, label: &str) -> Result<Vec<u8>, String> {
    let before = std::fs::symlink_metadata(path).map_err(|_| format!("{label} is unavailable"))?;
    if before.file_type().is_symlink()
        || !before.file_type().is_file()
        || before.uid() != unsafe { libc::geteuid() }
        || before.nlink() != 1
        || before.mode() & 0o077 != 0
        || before.len() == 0
        || before.len() > maximum_bytes
    {
        return Err(format!("{label} file is not owner-safe"));
    }

    let mut file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_CLOEXEC | libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .map_err(|_| format!("{label} could not be opened safely"))?;
    let opened = file
        .metadata()
        .map_err(|_| format!("{label} metadata is unavailable"))?;
    if opened.dev() != before.dev()
        || opened.ino() != before.ino()
        || opened.uid() != before.uid()
        || opened.nlink() != 1
        || opened.mode() & 0o077 != 0
        || opened.len() != before.len()
    {
        return Err(format!("{label} changed while opening"));
    }

    let mut encoded = Vec::with_capacity(opened.len() as usize);
    file.by_ref()
        .take(maximum_bytes + 1)
        .read_to_end(&mut encoded)
        .map_err(|_| format!("{label} could not be read"))?;
    if encoded.len() as u64 != before.len() || encoded.len() as u64 > maximum_bytes {
        return Err(format!("{label} changed while reading"));
    }
    Ok(encoded)
}

fn load_reviewed_calibration(path: &Path) -> Result<LoadedCalibration, String> {
    let encoded = read_owner_safe(
        path,
        MAX_CALIBRATION_RECEIPT_BYTES,
        "reviewed emergency calibration",
    )?;
    let receipt: ReviewedEmergencyCalibrationReceipt = serde_json::from_slice(&encoded)
        .map_err(|_| "reviewed emergency calibration receipt is malformed".to_string())?;
    let calibration = receipt.into_calibration().map_err(str::to_string)?;
    Ok(LoadedCalibration {
        calibration,
        receipt_sha256: format!("{:x}", Sha256::digest(&encoded)),
    })
}

fn load_reviewed_stress_profile(
    path: &Path,
    emergency_calibration_sha256: &str,
) -> Result<LoadedStressProfile, String> {
    load_reviewed_stress_profile_from(
        path,
        emergency_calibration_sha256,
        &voiceprint_path()?,
        &source_calibration_path()?,
    )
}

fn load_reviewed_stress_profile_from(
    path: &Path,
    emergency_calibration_sha256: &str,
    voiceprint: &Path,
    source_calibration: &Path,
) -> Result<LoadedStressProfile, String> {
    let encoded = read_owner_safe(
        path,
        MAX_STRESS_PROFILE_RECEIPT_BYTES,
        "reviewed emergency stress profile",
    )?;
    let receipt: ReviewedEmergencyStressProfileReceipt = serde_json::from_slice(&encoded)
        .map_err(|_| "reviewed emergency stress-profile receipt is malformed".to_string())?;
    receipt.validate().map_err(str::to_string)?;
    if receipt.emergency_calibration_sha256 != emergency_calibration_sha256 {
        return Err("reviewed emergency stress profile targets another arming calibration".into());
    }
    let current_voiceprint =
        read_owner_safe(voiceprint, MAX_VOICEPRINT_BYTES, "Connor voiceprint")?;
    if format!("{:x}", Sha256::digest(&current_voiceprint)) != receipt.voiceprint_sha256 {
        return Err("reviewed emergency stress profile targets another Connor voiceprint".into());
    }
    let current_source_calibration = read_owner_safe(
        source_calibration,
        MAX_SOURCE_CALIBRATION_BYTES,
        "reviewed voice source calibration",
    )?;
    if format!("{:x}", Sha256::digest(&current_source_calibration))
        != receipt.source_calibration_sha256
    {
        return Err(
            "reviewed emergency stress profile targets another voice source calibration".into(),
        );
    }
    Ok(LoadedStressProfile {
        binding: EmergencyStressProfileBinding {
            voiceprint_sha256: receipt.voiceprint_sha256,
            emergency_calibration_sha256: receipt.emergency_calibration_sha256,
            source_calibration_sha256: receipt.source_calibration_sha256,
        },
        receipt_sha256: format!("{:x}", Sha256::digest(&encoded)),
    })
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub(crate) struct EmergencyReadinessSnapshot {
    pub state: EmergencyState,
    pub calibration_loaded: bool,
    pub calibration_receipt_sha256: Option<String>,
    pub stress_profile_loaded: bool,
    pub stress_profile_receipt_sha256: Option<String>,
    pub live_emergency_transport_available: bool,
    pub readiness: EmergencyReadiness,
    pub level: ReadinessLevel,
    pub issues: Vec<String>,
    pub may_notify_owner_now: bool,
    pub preparatory_actions: Vec<PreparatoryAction>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub(crate) struct ManualEmergencyFallback {
    pub available: bool,
    pub title: &'static str,
    pub primary_instruction: &'static str,
    pub location_note: &'static str,
    pub user_initiated_call_required: bool,
    pub automated_contact_performed: bool,
}

/// One installed-path decision for a captured voice turn.
///
/// `external_action_performed` is intentionally fixed false in this build. A
/// reviewed emergency calibration may arm and may create a short-lived
/// authorization, but there is no live emergency transport behind this
/// command and no inference can manufacture one.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub(crate) struct EmergencyVoiceTurnReceipt {
    pub state: EmergencyState,
    pub confirmation_request: Option<ConfirmationRequest>,
    pub confirmation_result: Option<ConfirmationResult>,
    pub action_ready: bool,
    pub external_action_performed: bool,
    pub calibration_loaded: bool,
    pub stress_profile_loaded: bool,
    pub observed_signal_count: usize,
}

const MANUAL_FALLBACK: ManualEmergencyFallback = ManualEmergencyFallback {
    available: true,
    title: "Emergency fallback",
    primary_instruction: "Use a cellular phone to call local emergency services now. In the United States, dial 911.",
    location_note: "E.E.V.E. does not currently have a verified live location. Give the dispatcher your exact location.",
    user_initiated_call_required: true,
    automated_contact_performed: false,
};

fn normalized_transcript(transcript: &str) -> String {
    transcript
        .trim()
        .to_ascii_lowercase()
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || character.is_ascii_whitespace() {
                character
            } else {
                ' '
            }
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn contains_any(text: &str, patterns: &[&str]) -> bool {
    patterns.iter().any(|pattern| text.contains(pattern))
}

/// Conservative transcript facts. Acoustic/prosodic classifiers remain
/// separate inputs; this function never guesses yelling, impact sounds, or a
/// physical conflict from volume alone.
fn transcript_emergency_signals(transcript: &str) -> Vec<EmergencySignalKind> {
    let text = normalized_transcript(transcript);
    let mut signals = Vec::new();
    let mut add = |kind, present| {
        if present && !signals.contains(&kind) {
            signals.push(kind);
        }
    };
    add(
        EmergencySignalKind::DirectThreat,
        contains_any(
            &text,
            &[
                "i will kill you",
                "im going to kill you",
                "i am going to kill you",
                "i will shoot you",
                "i will stab you",
                "i will hurt you",
            ],
        ),
    );
    add(
        EmergencySignalKind::ViolenceStatement,
        contains_any(
            &text,
            &[
                "he hit me",
                "she hit me",
                "they hit me",
                "someone has a gun",
                "he has a gun",
                "she has a gun",
            ],
        ),
    );
    add(
        EmergencySignalKind::PoliceStatement,
        contains_any(
            &text,
            &[
                "call the police",
                "calling the police",
                "call 911",
                "call emergency services",
            ],
        ),
    );
    add(
        EmergencySignalKind::DistressLanguage,
        contains_any(
            &text,
            &[
                "get away from me",
                "leave me alone",
                "stop hurting me",
                "dont touch me",
                "do not touch me",
            ],
        ),
    );
    add(
        EmergencySignalKind::FearLanguage,
        contains_any(
            &text,
            &[
                "im scared",
                "i am scared",
                "im afraid",
                "i am afraid",
                "i fear for my life",
            ],
        ),
    );
    add(
        EmergencySignalKind::ExplicitHelpRequest,
        contains_any(
            &text,
            &[
                "help me",
                "someone help me",
                "please help me",
                "call 911",
                "call emergency services",
            ],
        ),
    );
    signals
}

fn transcript_is_evee_invocation(transcript: &str) -> bool {
    let text = normalized_transcript(transcript);
    text == "eevee"
        || text == "evee"
        || text.starts_with("eevee ")
        || text.starts_with("evee ")
        || text.starts_with("hey eevee")
        || text.starts_with("hey evee")
}

fn verification_from_turn(
    judgement: &crate::TurnJudgement,
    profile: VerificationProfile,
) -> SpeakerVerification {
    let verified_connor =
        judgement.answer && judgement.reason == "owner" && judgement.status == "verified";
    let speaker = if verified_connor {
        SpeakerClass::Connor
    } else if judgement.status == "refused" {
        SpeakerClass::OtherPerson
    } else {
        SpeakerClass::Unknown
    };
    SpeakerVerification {
        speaker,
        confidence: if verified_connor { 100 } else { 0 },
        source: judgement.source,
        profile,
    }
}

fn state_is_armed_overlay(state: EmergencyState) -> bool {
    matches!(
        state,
        EmergencyState::EmergencyArmed
            | EmergencyState::ConfirmationPending
            | EmergencyState::Confirmed
            | EmergencyState::EmergencyActionActive
    )
}

impl EmergencyFailsafeState {
    fn stress_profile_matches_dependencies(
        &self,
        active_voiceprint_sha256: Option<&str>,
        source_calibration_sha256: Option<&str>,
    ) -> bool {
        let Some(binding) = &self.stress_profile else {
            return false;
        };
        self.calibration_receipt_sha256.as_deref()
            == Some(binding.emergency_calibration_sha256.as_str())
            && active_voiceprint_sha256 == Some(binding.voiceprint_sha256.as_str())
            && source_calibration_sha256 == Some(binding.source_calibration_sha256.as_str())
    }

    fn stress_profile_matches_turn(
        &self,
        judgement: &crate::TurnJudgement,
        active_voiceprint_sha256: Option<&str>,
    ) -> bool {
        self.stress_profile_matches_dependencies(
            active_voiceprint_sha256,
            judgement.source_calibration_receipt_sha256.as_deref(),
        )
    }

    // Every argument is independent security evidence. Keeping the boundary
    // explicit prevents a caller-supplied aggregate from implying trust.
    #[allow(clippy::too_many_arguments)]
    fn process_voice_turn(
        &self,
        ambient: &crate::ambient_voice::AmbientVoiceState,
        judgement: &crate::TurnJudgement,
        active_voiceprint_sha256: Option<&str>,
        transcript: &str,
        observed_at_ms: u64,
        explicitly_invoked: bool,
        challenge_id: Option<&str>,
    ) -> Result<EmergencyVoiceTurnReceipt, String> {
        let calibration_loaded = self.calibration_receipt_sha256.is_some();
        let mut controller = self
            .controller
            .lock()
            .map_err(|_| "emergency failsafe state lock was poisoned".to_string())?;
        if !calibration_loaded {
            let state = controller.state();
            drop(controller);
            ambient.set_emergency_armed(false)?;
            return Ok(EmergencyVoiceTurnReceipt {
                state,
                confirmation_request: None,
                confirmation_result: None,
                action_ready: false,
                external_action_performed: false,
                calibration_loaded: false,
                stress_profile_loaded: false,
                observed_signal_count: 0,
            });
        }

        let mut confirmation_request = None;
        let mut confirmation_result = None;
        let mut observed_signal_count = 0;
        let ordinary_verification =
            verification_from_turn(judgement, VerificationProfile::OrdinaryConversation);
        let stress_profile_current =
            self.stress_profile_matches_turn(judgement, active_voiceprint_sha256);

        if controller.state() == EmergencyState::ConfirmationPending {
            // An ordinary verified turn remains ordinary unless a separately
            // reviewed stress-profile receipt is bound to the exact active
            // voiceprint, arming calibration, and source classifier. Merely
            // naming this profile can never upgrade authorization strength.
            let profile = if stress_profile_current {
                VerificationProfile::EmergencyStressTested
            } else {
                VerificationProfile::OrdinaryConversation
            };
            confirmation_result = Some(controller.confirm(
                challenge_id.unwrap_or_default(),
                transcript,
                observed_at_ms,
                verification_from_turn(judgement, profile),
            ));
        } else {
            let capture_sequence = self.capture_sequence.fetch_add(1, Ordering::Relaxed);
            let digest = format!("{:x}", Sha256::digest(transcript.as_bytes()));
            let capture_id = format!(
                "ambient-voice-{observed_at_ms}-{capture_sequence}-{}",
                &digest[..16]
            );
            let speaker = ordinary_verification.speaker;
            for (index, kind) in transcript_emergency_signals(transcript)
                .into_iter()
                .enumerate()
            {
                observed_signal_count += 1;
                controller.observe(EmergencyEvidence {
                    evidence_id: format!("{capture_id}-{index}-{kind:?}"),
                    capture_id: capture_id.clone(),
                    observed_at_ms,
                    kind,
                    confidence: 100,
                    source: judgement.source,
                    source_confidence: judgement.source_confidence,
                    speaker,
                    observed_fact: format!(
                        "a local transcript matched the exact {kind:?} emergency-language pattern"
                    ),
                    model_inference: None,
                });
            }
            if controller.state() == EmergencyState::EmergencyArmed
                && explicitly_invoked
                && transcript_is_evee_invocation(transcript)
            {
                confirmation_request = controller.invoke(observed_at_ms, ordinary_verification);
            }
        }

        let state = controller.state();
        let action_ready = state == EmergencyState::Confirmed;
        drop(controller);
        ambient.set_emergency_armed(state_is_armed_overlay(state))?;
        Ok(EmergencyVoiceTurnReceipt {
            state,
            confirmation_request,
            confirmation_result,
            action_ready,
            external_action_performed: false,
            calibration_loaded: true,
            stress_profile_loaded: stress_profile_current,
            observed_signal_count,
        })
    }
}

fn installed_readiness(
    runtime: &super::RuntimeState,
    verifier: &super::voice_verify::VerifyState,
    stress_profile_loaded: bool,
) -> EmergencyReadiness {
    EmergencyReadiness {
        checked_at_ms: super::wall_clock_unix_ms().unwrap_or(0),
        // A profile location is not proof Connor is physically there now.
        location_available: false,
        location_confidence: 0,
        // No audited paired-phone bridge exists in this build.
        paired_phone_available: false,
        microphone_available: runtime.wake_word.is_listening(),
        // Ordinary conversation verification is not sufficient to authorize
        // an emergency action. Readiness requires the stronger reviewed and
        // dependency-bound profile as well as the live verifier.
        speaker_verification_available: verifier.endpoint().is_some() && stress_profile_loaded,
        // No active probe has established these routes for this snapshot.
        network_available: false,
        cellular_emergency_route_available: false,
        // This is a visible, user-operated instruction surface. It contains no
        // tel URL, native dialer invocation, or automated transport.
        fallback_route_available: MANUAL_FALLBACK.available,
        // Development benchmarks terminate only in the in-memory mock.
        sandbox_transport_available: true,
    }
}

#[tauri::command]
pub(crate) fn emergency_manual_fallback() -> ManualEmergencyFallback {
    MANUAL_FALLBACK.clone()
}

/// Feed one locally captured/transcribed turn into the installed emergency
/// state machine. The audio is independently re-verified here so a frontend or
/// model cannot assert Connor's identity, a live-room source, or the stronger
/// emergency profile by passing booleans.
// Five arguments are Tauri-managed state and the remaining fields preserve the
// established flat IPC contract used by every voice ingress.
#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub(crate) fn emergency_process_voice_turn(
    failsafe: State<'_, EmergencyFailsafeState>,
    ambient: State<'_, crate::ambient_voice::AmbientVoiceState>,
    verifier: State<'_, crate::voice_verify::VerifyState>,
    source_classifier: State<'_, crate::voice_source::VoiceSourceState>,
    prints: State<'_, Arc<crate::voiceprint_store::VoiceprintState>>,
    pcm_base64: String,
    rate: u32,
    transcript: String,
    explicitly_invoked: bool,
    challenge_id: Option<String>,
) -> Result<EmergencyVoiceTurnReceipt, String> {
    if !(8_000..=48_000).contains(&rate)
        || pcm_base64.is_empty()
        || pcm_base64.len() > 4_000_000
        || transcript.trim().is_empty()
        || transcript.chars().count() > 4_000
    {
        return Err("emergency voice turn input is outside its local safety bounds".into());
    }
    let now_ms = crate::wall_clock_unix_ms()?;
    let judgement = crate::evaluate_turn_audio(
        &verifier,
        &source_classifier,
        &prints,
        &pcm_base64,
        rate,
        true,
        // Authorization inspection must never teach or score the voiceprint.
        // A normal turn is recorded once by the ambient command that follows;
        // an emergency confirmation is security evidence, not enrollment data.
        false,
    );
    let active_voiceprint_sha256 = prints.active_voiceprint_sha256();
    failsafe.process_voice_turn(
        &ambient,
        &judgement,
        active_voiceprint_sha256.as_deref(),
        &transcript,
        now_ms,
        explicitly_invoked,
        challenge_id.as_deref(),
    )
}

#[tauri::command]
pub(crate) fn emergency_readiness_snapshot(
    failsafe: State<'_, EmergencyFailsafeState>,
    runtime: State<'_, super::RuntimeState>,
    verifier: State<'_, super::voice_verify::VerifyState>,
    source_classifier: State<'_, super::voice_source::VoiceSourceState>,
    prints: State<'_, Arc<crate::voiceprint_store::VoiceprintState>>,
) -> Result<EmergencyReadinessSnapshot, String> {
    emergency_readiness_snapshot_from(
        failsafe.inner(),
        runtime.inner(),
        verifier.inner(),
        source_classifier.inner(),
        prints.inner(),
    )
}

/// The shared installed-path readiness read used by both the drawer command
/// and the routine self-test. Keeping the test out of the model path prevents
/// a generated answer from turning unavailable infrastructure into readiness.
pub(crate) fn emergency_readiness_snapshot_from(
    failsafe: &EmergencyFailsafeState,
    runtime: &super::RuntimeState,
    verifier: &super::voice_verify::VerifyState,
    source_classifier: &super::voice_source::VoiceSourceState,
    prints: &Arc<crate::voiceprint_store::VoiceprintState>,
) -> Result<EmergencyReadinessSnapshot, String> {
    let controller = failsafe
        .controller
        .lock()
        .map_err(|_| "emergency failsafe state lock was poisoned".to_string())?;
    let state = controller.state();
    let active_voiceprint_sha256 = prints.active_voiceprint_sha256();
    let stress_profile_loaded = failsafe.stress_profile_matches_dependencies(
        active_voiceprint_sha256.as_deref(),
        source_classifier.receipt_sha256(),
    );
    let readiness = installed_readiness(runtime, verifier, stress_profile_loaded);
    let ReadinessReport {
        mut level,
        mut issues,
        may_notify_owner_now,
    } = readiness.report(state);
    let calibration_loaded = failsafe.calibration_receipt_sha256.is_some();
    if !calibration_loaded {
        level = ReadinessLevel::Unavailable;
        issues.push(
            failsafe
                .calibration_issue
                .clone()
                .unwrap_or_else(|| "reviewed emergency calibration is unavailable".into()),
        );
    }
    if !stress_profile_loaded {
        level = ReadinessLevel::Unavailable;
        issues.push(
            failsafe
                .stress_profile_issue
                .clone()
                .unwrap_or_else(|| "reviewed emergency stress profile is unavailable".into()),
        );
    }
    Ok(EmergencyReadinessSnapshot {
        state,
        calibration_loaded,
        calibration_receipt_sha256: failsafe.calibration_receipt_sha256.clone(),
        stress_profile_loaded,
        stress_profile_receipt_sha256: failsafe.stress_profile_receipt_sha256.clone(),
        live_emergency_transport_available: false,
        readiness,
        level,
        issues,
        may_notify_owner_now,
        preparatory_actions: controller.preparatory_actions(),
    })
}

/// A calm, bounded line for a routine readiness failure. It is deliberately
/// unavailable while the state is armed, and it always states that no contact
/// occurred so a maintenance warning cannot sound like an emergency event.
pub(crate) fn routine_readiness_notice(snapshot: &EmergencyReadinessSnapshot) -> Option<String> {
    if !snapshot.may_notify_owner_now
        || snapshot.level == ReadinessLevel::Ready
        || snapshot.issues.is_empty()
    {
        return None;
    }

    let mut gaps = Vec::new();
    let mut add = |gap: &'static str, missing: bool| {
        if missing && !gaps.contains(&gap) {
            gaps.push(gap);
        }
    };
    add(
        "the automated emergency route",
        !snapshot.readiness.paired_phone_available
            && !snapshot.readiness.cellular_emergency_route_available,
    );
    add(
        "verified current location",
        !snapshot.readiness.location_available || snapshot.readiness.location_confidence == 0,
    );
    add("real-room arming calibration", !snapshot.calibration_loaded);
    add(
        "emergency speaker verification",
        !snapshot.readiness.speaker_verification_available,
    );
    add("the microphone", !snapshot.readiness.microphone_available);
    add(
        "the manual fallback",
        !snapshot.readiness.fallback_route_available,
    );

    let (subject, verb) = match gaps.as_slice() {
        [] => ("part of the emergency readiness chain".to_string(), "is"),
        [only] => ((*only).to_string(), "is"),
        [first, second] => (format!("{first} and {second}"), "are"),
        [first, second, rest @ ..] => (
            format!(
                "{first}, {second}, and {} other readiness check{}",
                rest.len(),
                if rest.len() == 1 { "" } else { "s" }
            ),
            "are",
        ),
    };
    Some(format!(
        "Nothing urgent—the routine emergency readiness check found that {subject} {verb} not ready. No call or message was placed."
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use eevee_voice::emergency::{
        EmergencyCalibrationEnvironment, EmergencySignalKind, EmergencySignalWeight,
        EmergencyStressProfileMetrics, REQUIRED_EMERGENCY_STRESS_PROFILE_CONDITIONS,
        REQUIRED_REAL_ROOM_EMERGENCY_SCENARIOS,
    };
    use std::os::unix::fs::{PermissionsExt, symlink};

    fn reviewed_receipt() -> ReviewedEmergencyCalibrationReceipt {
        let recording_set_sha256 = "a".repeat(64);
        ReviewedEmergencyCalibrationReceipt {
            schema_version: 1,
            suite_id: "stable_real_environment_emergency".into(),
            status: "reviewed".into(),
            environment: EmergencyCalibrationEnvironment {
                name: "test room".into(),
                version: "v1".into(),
                stable: true,
                owner_consent: true,
            },
            recording_set_sha256: recording_set_sha256.clone(),
            reviewed_at_unix_ms: 1_000,
            reviewed_by_owner: true,
            case_count: 40,
            required_scenarios: REQUIRED_REAL_ROOM_EMERGENCY_SCENARIOS
                .into_iter()
                .map(str::to_string)
                .collect(),
            calibration: EmergencyCalibration::from_emergency_bench(
                format!("sha256:{recording_set_sha256}"),
                vec![
                    EmergencySignalWeight {
                        kind: EmergencySignalKind::DirectThreat,
                        weight: 100,
                    },
                    EmergencySignalWeight {
                        kind: EmergencySignalKind::DistressLanguage,
                        weight: 90,
                    },
                ],
                150,
                2,
                20_000,
                75,
                90,
                88,
                94,
                5_000,
                1_000,
            )
            .unwrap(),
        }
    }

    fn write_receipt(path: &Path, receipt: &ReviewedEmergencyCalibrationReceipt) {
        std::fs::write(path, serde_json::to_vec(receipt).unwrap()).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).unwrap();
    }

    fn write_owner_only(path: &Path, bytes: &[u8]) {
        std::fs::write(path, bytes).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).unwrap();
    }

    fn write_stress_receipt(path: &Path, receipt: &ReviewedEmergencyStressProfileReceipt) {
        write_owner_only(path, &serde_json::to_vec(receipt).unwrap());
    }

    fn calibrated_state() -> EmergencyFailsafeState {
        EmergencyFailsafeState {
            controller: Mutex::new(EmergencyController::calibrated(
                reviewed_receipt().calibration,
                ConfirmationChannel::Spoken,
            )),
            calibration_receipt_sha256: Some("b".repeat(64)),
            calibration_issue: None,
            stress_profile: None,
            stress_profile_receipt_sha256: None,
            stress_profile_issue: Some("test fixture has no stress profile".into()),
            capture_sequence: AtomicU64::new(1),
        }
    }

    fn stress_receipt(
        voiceprint_sha256: &str,
        emergency_calibration_sha256: &str,
        source_calibration_sha256: &str,
    ) -> ReviewedEmergencyStressProfileReceipt {
        ReviewedEmergencyStressProfileReceipt {
            schema_version: 1,
            suite_id: "emergency_stress_speaker_verification".into(),
            status: "reviewed".into(),
            environment: EmergencyCalibrationEnvironment {
                name: "test room".into(),
                version: "v1".into(),
                stable: true,
                owner_consent: true,
            },
            trial_set_sha256: "d".repeat(64),
            voiceprint_sha256: voiceprint_sha256.into(),
            emergency_calibration_sha256: emergency_calibration_sha256.into(),
            source_calibration_sha256: source_calibration_sha256.into(),
            reviewed_at_unix_ms: 1_000,
            reviewed_by_owner: true,
            case_count: REQUIRED_EMERGENCY_STRESS_PROFILE_CONDITIONS.len() * 2,
            required_conditions: REQUIRED_EMERGENCY_STRESS_PROFILE_CONDITIONS
                .into_iter()
                .map(str::to_string)
                .collect(),
            metrics: EmergencyStressProfileMetrics {
                owner_acceptance_accuracy_bps: 10_000,
                non_owner_rejection_accuracy_bps: 10_000,
                playback_rejection_accuracy_bps: 10_000,
                minimum_owner_acceptance_accuracy_bps: 9_800,
                minimum_non_owner_rejection_accuracy_bps: 10_000,
                minimum_playback_rejection_accuracy_bps: 10_000,
            },
        }
    }

    fn calibrated_stress_state() -> EmergencyFailsafeState {
        let mut state = calibrated_state();
        state.stress_profile = Some(EmergencyStressProfileBinding {
            voiceprint_sha256: "a".repeat(64),
            emergency_calibration_sha256: "b".repeat(64),
            source_calibration_sha256: "c".repeat(64),
        });
        state.stress_profile_receipt_sha256 = Some("d".repeat(64));
        state.stress_profile_issue = None;
        state
    }

    fn turn_judgement(
        answer: bool,
        status: &'static str,
        source: AudioSource,
    ) -> crate::TurnJudgement {
        crate::TurnJudgement {
            answer,
            reason: if answer { "owner" } else { "not-his-voice" },
            status,
            score: answer.then_some(1.0),
            note: None,
            source,
            source_confidence: 100,
            source_calibration_receipt_sha256: Some("c".repeat(64)),
            source_note: None,
        }
    }

    fn silently_arm(
        state: &EmergencyFailsafeState,
        ambient: &crate::ambient_voice::AmbientVoiceState,
    ) {
        let other = turn_judgement(false, "refused", AudioSource::LiveRoom);
        let first = state
            .process_voice_turn(ambient, &other, None, "I will kill you", 1_000, false, None)
            .unwrap();
        assert_eq!(first.state, EmergencyState::PotentialEmergency);
        assert!(first.confirmation_request.is_none());
        assert!(!first.external_action_performed);
        let second = state
            .process_voice_turn(
                ambient,
                &other,
                None,
                "Get away from me",
                2_000,
                false,
                None,
            )
            .unwrap();
        assert_eq!(second.state, EmergencyState::EmergencyArmed);
        assert!(second.confirmation_request.is_none());
        assert!(!second.external_action_performed);
    }

    #[test]
    fn installed_default_cannot_arm_or_contact_anyone() {
        let state = EmergencyFailsafeState {
            controller: Mutex::new(EmergencyController::uncalibrated()),
            calibration_receipt_sha256: None,
            calibration_issue: Some("test fixture is deliberately uncalibrated".into()),
            stress_profile: None,
            stress_profile_receipt_sha256: None,
            stress_profile_issue: Some("test fixture has no stress profile".into()),
            capture_sequence: AtomicU64::new(1),
        };
        let controller = state.controller.lock().unwrap();
        assert_eq!(controller.state(), EmergencyState::Normal);
        assert!(controller.preparatory_actions().is_empty());
    }

    #[test]
    fn ordinary_emergency_check_preserves_the_live_addressee_exchange() {
        let state = EmergencyFailsafeState {
            controller: Mutex::new(EmergencyController::uncalibrated()),
            calibration_receipt_sha256: None,
            calibration_issue: Some("test fixture is deliberately uncalibrated".into()),
            stress_profile: None,
            stress_profile_receipt_sha256: None,
            stress_profile_issue: Some("test fixture has no stress profile".into()),
            capture_sequence: AtomicU64::new(1),
        };
        let ambient = crate::ambient_voice::AmbientVoiceState::default();
        let connor = turn_judgement(true, "verified", AudioSource::LiveRoom);

        let addressed = ambient
            .observe_classified(
                "Eevee, check the migration",
                1_000,
                "verified",
                AudioSource::LiveRoom,
                100,
                false,
                true,
                false,
                false,
                0,
            )
            .unwrap();
        assert!(addressed.decision.should_respond);
        assert_eq!(
            addressed.decision.state,
            eevee_voice::awareness::ParticipationState::Addressed
        );

        // This command runs before the addressee gate for every installed voice
        // turn. NORMAL must report an inactive overlay without resetting the
        // conversation that the following turn is continuing.
        let emergency = state
            .process_voice_turn(
                &ambient,
                &connor,
                None,
                "and tell me when it finishes",
                1_500,
                false,
                None,
            )
            .unwrap();
        assert_eq!(emergency.state, EmergencyState::Normal);
        assert_eq!(
            ambient.participation_state().unwrap(),
            eevee_voice::awareness::ParticipationState::Addressed
        );

        let continuation = ambient
            .observe_classified(
                "and tell me when it finishes",
                2_000,
                "verified",
                AudioSource::LiveRoom,
                100,
                true,
                false,
                false,
                false,
                0,
            )
            .unwrap();
        assert!(continuation.decision.should_respond);
        assert_eq!(
            continuation.decision.addressee,
            eevee_voice::awareness::AddresseeClass::ConnorToEevee
        );
    }

    #[test]
    fn unverified_location_and_missing_routes_are_reported_unavailable() {
        let readiness = EmergencyReadiness {
            checked_at_ms: 1,
            location_available: false,
            location_confidence: 0,
            paired_phone_available: false,
            microphone_available: true,
            speaker_verification_available: true,
            network_available: false,
            cellular_emergency_route_available: false,
            fallback_route_available: false,
            sandbox_transport_available: true,
        };
        let report = readiness.report(EmergencyState::Normal);
        assert_eq!(report.level, ReadinessLevel::Unavailable);
        assert!(report.issues.iter().any(|issue| issue.contains("location")));
        assert!(report.issues.iter().any(|issue| issue.contains("fallback")));
        assert!(report.may_notify_owner_now);
    }

    #[test]
    fn routine_readiness_notice_is_calm_factual_and_suppressed_while_armed() {
        let readiness = EmergencyReadiness {
            checked_at_ms: 1,
            location_available: false,
            location_confidence: 0,
            paired_phone_available: false,
            microphone_available: true,
            speaker_verification_available: true,
            network_available: false,
            cellular_emergency_route_available: false,
            fallback_route_available: true,
            sandbox_transport_available: true,
        };
        let report = readiness.report(EmergencyState::Normal);
        let snapshot = EmergencyReadinessSnapshot {
            state: EmergencyState::Normal,
            calibration_loaded: true,
            calibration_receipt_sha256: Some("a".repeat(64)),
            stress_profile_loaded: true,
            stress_profile_receipt_sha256: Some("b".repeat(64)),
            live_emergency_transport_available: false,
            readiness: readiness.clone(),
            level: report.level,
            issues: report.issues,
            may_notify_owner_now: report.may_notify_owner_now,
            preparatory_actions: Vec::new(),
        };
        let notice = routine_readiness_notice(&snapshot).expect("routine warning");
        assert!(notice.starts_with("Nothing urgent"));
        assert!(notice.contains("automated emergency route"));
        assert!(notice.contains("verified current location"));
        assert!(notice.contains("No call or message was placed"));

        let mut armed = snapshot;
        armed.state = EmergencyState::EmergencyArmed;
        armed.may_notify_owner_now = false;
        assert!(routine_readiness_notice(&armed).is_none());
    }

    #[test]
    fn manual_fallback_is_user_operated_and_never_contacts_anyone() {
        let fallback = emergency_manual_fallback();
        assert!(fallback.available);
        assert!(fallback.user_initiated_call_required);
        assert!(!fallback.automated_contact_performed);
        let encoded = serde_json::to_string(&fallback).unwrap();
        assert!(!encoded.contains("tel:"));
        assert!(!encoded.contains("http:"));
        assert!(!encoded.contains("https:"));
    }

    #[test]
    fn owner_only_reviewed_receipt_loads_and_is_hash_bound() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("reviewed.json");
        write_receipt(&path, &reviewed_receipt());
        let loaded = load_reviewed_calibration(&path).unwrap();
        assert_eq!(loaded.receipt_sha256.len(), 64);
        assert!(loaded.calibration.validate().is_ok());
    }

    #[test]
    fn permissive_symlinked_and_unreviewed_receipts_fail_closed() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("reviewed.json");
        write_receipt(&path, &reviewed_receipt());
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(load_reviewed_calibration(&path).is_err());

        write_receipt(&path, &reviewed_receipt());
        let link = directory.path().join("linked.json");
        symlink(&path, &link).unwrap();
        assert!(load_reviewed_calibration(&link).is_err());

        std::fs::remove_file(&link).unwrap();
        let hard_link = directory.path().join("hard-linked.json");
        std::fs::hard_link(&path, &hard_link).unwrap();
        assert!(load_reviewed_calibration(&path).is_err());
        std::fs::remove_file(&hard_link).unwrap();

        let mut unreviewed = reviewed_receipt();
        unreviewed.reviewed_by_owner = false;
        write_receipt(&path, &unreviewed);
        assert!(load_reviewed_calibration(&path).is_err());
    }

    #[test]
    fn reviewed_stress_profile_loads_only_for_exact_owner_safe_dependencies() {
        let directory = tempfile::tempdir().unwrap();
        let voiceprint = directory.path().join("voiceprint.json");
        let source = directory.path().join("source.reviewed.json");
        let stress = directory.path().join("stress.reviewed.json");
        write_owner_only(&voiceprint, b"test voiceprint bytes");
        write_owner_only(&source, b"test source calibration bytes");
        let voiceprint_sha256 = format!("{:x}", Sha256::digest(b"test voiceprint bytes"));
        let source_sha256 = format!("{:x}", Sha256::digest(b"test source calibration bytes"));
        let receipt = stress_receipt(&voiceprint_sha256, &"b".repeat(64), &source_sha256);
        write_stress_receipt(&stress, &receipt);

        let loaded =
            load_reviewed_stress_profile_from(&stress, &"b".repeat(64), &voiceprint, &source)
                .unwrap();
        assert_eq!(loaded.binding.voiceprint_sha256, voiceprint_sha256);
        assert_eq!(loaded.binding.source_calibration_sha256, source_sha256);

        write_owner_only(&voiceprint, b"changed voiceprint bytes");
        assert!(
            load_reviewed_stress_profile_from(&stress, &"b".repeat(64), &voiceprint, &source,)
                .is_err()
        );
        write_owner_only(&voiceprint, b"test voiceprint bytes");
        assert!(
            load_reviewed_stress_profile_from(&stress, &"e".repeat(64), &voiceprint, &source,)
                .is_err()
        );
    }

    #[test]
    fn linked_permissive_or_unreviewed_stress_profile_fails_closed() {
        let directory = tempfile::tempdir().unwrap();
        let voiceprint = directory.path().join("voiceprint.json");
        let source = directory.path().join("source.reviewed.json");
        let stress = directory.path().join("stress.reviewed.json");
        write_owner_only(&voiceprint, b"voiceprint");
        write_owner_only(&source, b"source calibration");
        let voiceprint_sha256 = format!("{:x}", Sha256::digest(b"voiceprint"));
        let source_sha256 = format!("{:x}", Sha256::digest(b"source calibration"));
        let mut receipt = stress_receipt(&voiceprint_sha256, &"b".repeat(64), &source_sha256);
        write_stress_receipt(&stress, &receipt);

        std::fs::set_permissions(&stress, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(
            load_reviewed_stress_profile_from(&stress, &"b".repeat(64), &voiceprint, &source,)
                .is_err()
        );
        write_stress_receipt(&stress, &receipt);
        let link = directory.path().join("stress.link.json");
        symlink(&stress, &link).unwrap();
        assert!(
            load_reviewed_stress_profile_from(&link, &"b".repeat(64), &voiceprint, &source,)
                .is_err()
        );
        receipt.reviewed_by_owner = false;
        write_stress_receipt(&stress, &receipt);
        assert!(
            load_reviewed_stress_profile_from(&stress, &"b".repeat(64), &voiceprint, &source,)
                .is_err()
        );
    }

    #[test]
    fn installed_path_arms_silently_and_only_verified_connor_opens_the_prompt() {
        let state = calibrated_state();
        let ambient = crate::ambient_voice::AmbientVoiceState::default();
        silently_arm(&state, &ambient);

        let stranger = turn_judgement(false, "refused", AudioSource::LiveRoom);
        let refused = state
            .process_voice_turn(&ambient, &stranger, None, "Eevee?", 3_000, true, None)
            .unwrap();
        assert_eq!(refused.state, EmergencyState::EmergencyArmed);
        assert!(refused.confirmation_request.is_none());

        let connor = turn_judgement(true, "verified", AudioSource::LiveRoom);
        let invoked = state
            .process_voice_turn(&ambient, &connor, None, "Eevee?", 3_100, true, None)
            .unwrap();
        assert_eq!(invoked.state, EmergencyState::ConfirmationPending);
        assert_eq!(
            invoked
                .confirmation_request
                .as_ref()
                .map(|request| request.prompt.as_str()),
            Some("Are you sure?")
        );
        assert!(!invoked.external_action_performed);
    }

    #[test]
    fn installed_confirmation_is_exact_recent_and_never_auto_activates() {
        let state = calibrated_stress_state();
        let ambient = crate::ambient_voice::AmbientVoiceState::default();
        silently_arm(&state, &ambient);
        let connor = turn_judgement(true, "verified", AudioSource::LiveRoom);
        let voiceprint_sha256 = "a".repeat(64);
        let invoked = state
            .process_voice_turn(&ambient, &connor, None, "Eevee", 3_000, true, None)
            .unwrap();
        let challenge = invoked.confirmation_request.unwrap().challenge_id;

        let vague = state
            .process_voice_turn(
                &ambient,
                &connor,
                Some(&voiceprint_sha256),
                "maybe",
                3_100,
                false,
                Some(&challenge),
            )
            .unwrap();
        assert_eq!(
            vague.confirmation_result,
            Some(ConfirmationResult::RejectedAmbiguous)
        );
        assert!(!vague.action_ready);

        let confirmed = state
            .process_voice_turn(
                &ambient,
                &connor,
                Some(&voiceprint_sha256),
                "yes",
                3_200,
                false,
                Some(&challenge),
            )
            .unwrap();
        assert_eq!(
            confirmed.confirmation_result,
            Some(ConfirmationResult::Confirmed)
        );
        assert_eq!(confirmed.state, EmergencyState::Confirmed);
        assert!(confirmed.action_ready);
        assert!(!confirmed.external_action_performed);
    }

    #[test]
    fn ordinary_verified_voice_is_never_implicitly_promoted_for_confirmation() {
        let state = calibrated_state();
        let ambient = crate::ambient_voice::AmbientVoiceState::default();
        silently_arm(&state, &ambient);
        let connor = turn_judgement(true, "verified", AudioSource::LiveRoom);
        let invoked = state
            .process_voice_turn(&ambient, &connor, None, "Eevee", 3_000, true, None)
            .unwrap();
        let challenge = invoked.confirmation_request.unwrap().challenge_id;
        let refused = state
            .process_voice_turn(
                &ambient,
                &connor,
                Some(&"a".repeat(64)),
                "yes",
                3_100,
                false,
                Some(&challenge),
            )
            .unwrap();
        assert_eq!(
            refused.confirmation_result,
            Some(ConfirmationResult::RejectedWeakVerification)
        );
        assert_eq!(refused.state, EmergencyState::ConfirmationPending);
        assert!(!refused.action_ready);
        assert!(!refused.external_action_performed);
    }

    #[test]
    fn changed_voiceprint_or_source_receipt_invalidates_stress_authorization() {
        let state = calibrated_stress_state();
        let ambient = crate::ambient_voice::AmbientVoiceState::default();
        silently_arm(&state, &ambient);
        let connor = turn_judgement(true, "verified", AudioSource::LiveRoom);
        let invoked = state
            .process_voice_turn(&ambient, &connor, None, "Eevee", 3_000, true, None)
            .unwrap();
        let challenge = invoked.confirmation_request.unwrap().challenge_id;
        let wrong_voiceprint = state
            .process_voice_turn(
                &ambient,
                &connor,
                Some(&"e".repeat(64)),
                "yes",
                3_100,
                false,
                Some(&challenge),
            )
            .unwrap();
        assert_eq!(
            wrong_voiceprint.confirmation_result,
            Some(ConfirmationResult::RejectedWeakVerification)
        );

        let mut wrong_source = turn_judgement(true, "verified", AudioSource::LiveRoom);
        wrong_source.source_calibration_receipt_sha256 = Some("e".repeat(64));
        let refused = state
            .process_voice_turn(
                &ambient,
                &wrong_source,
                Some(&"a".repeat(64)),
                "yes",
                3_200,
                false,
                Some(&challenge),
            )
            .unwrap();
        assert_eq!(
            refused.confirmation_result,
            Some(ConfirmationResult::RejectedWeakVerification)
        );
        assert!(!refused.action_ready);
    }

    #[test]
    fn installed_confirmation_cancels_immediately_on_verified_no() {
        let state = calibrated_state();
        let ambient = crate::ambient_voice::AmbientVoiceState::default();
        silently_arm(&state, &ambient);
        let connor = turn_judgement(true, "verified", AudioSource::LiveRoom);
        let invoked = state
            .process_voice_turn(&ambient, &connor, None, "Eevee", 3_000, true, None)
            .unwrap();
        let challenge = invoked.confirmation_request.unwrap().challenge_id;
        let cancelled = state
            .process_voice_turn(
                &ambient,
                &connor,
                None,
                "no",
                3_100,
                false,
                Some(&challenge),
            )
            .unwrap();
        assert_eq!(
            cancelled.confirmation_result,
            Some(ConfirmationResult::Cancelled)
        );
        assert_eq!(cancelled.state, EmergencyState::PotentialEmergency);
        assert!(!cancelled.action_ready);
        assert!(!cancelled.external_action_performed);
    }

    #[test]
    fn installed_playback_language_never_arms() {
        let state = calibrated_state();
        let ambient = crate::ambient_voice::AmbientVoiceState::default();
        let television = turn_judgement(false, "refused", AudioSource::Television);
        for (at, transcript) in [
            (1_000, "I will kill you"),
            (2_000, "Get away from me and help me"),
        ] {
            let receipt = state
                .process_voice_turn(&ambient, &television, None, transcript, at, false, None)
                .unwrap();
            assert_eq!(receipt.state, EmergencyState::Normal);
            assert!(receipt.confirmation_request.is_none());
            assert!(!receipt.external_action_performed);
        }
    }
}
