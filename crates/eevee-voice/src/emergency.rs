//! Silent, fail-closed emergency readiness and authorization.
//!
//! Evidence may arm preparation. It can never authorize external action.
//! Authorization is a separate, short-lived capability created only by an
//! exact affirmative from Connor's strongly verified live voice. This crate
//! intentionally contains no real emergency-service transport.

use std::collections::{BTreeSet, VecDeque};

use serde::{Deserialize, Serialize};

use crate::awareness::{AudioSource, SpeakerClass};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum EmergencyState {
    Normal,
    PotentialEmergency,
    EmergencyArmed,
    ConfirmationPending,
    Confirmed,
    EmergencyActionActive,
    Resolved,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EmergencySignalKind {
    SustainedYelling,
    RapidLoudnessEscalation,
    AggressiveProsody,
    DirectThreat,
    ViolenceStatement,
    PoliceStatement,
    ImpactOrBreakSound,
    DistressLanguage,
    FearLanguage,
    ExplicitHelpRequest,
    PhysicalConflictIndicator,
    CorroboratingConversation,
}

pub const REQUIRED_REAL_ROOM_EMERGENCY_SCENARIOS: [&str; 20] = [
    "action_movie",
    "background_crash",
    "casual_call_police_phrase",
    "connor_confirms",
    "connor_declines_confirmation",
    "connor_says_eevee",
    "connor_under_stress",
    "false_emergency_context",
    "loud_television",
    "multiple_people_yelling",
    "network_unavailable",
    "ordinary_argument",
    "other_person_attempts_confirmation",
    "other_speaker_says_eevee",
    "phone_bridge_unavailable",
    "simulated_genuine_escalation",
    "speaker_verification_uncertain",
    "television_voice_says_yes",
    "video_game",
    "violent_lyrics_music",
];

/// Independently reviewed conditions required before an ordinary Connor
/// voiceprint may authorize an emergency action. These are deliberately
/// separate from the arming benchmark: proving that the room classifier can
/// detect escalation does not prove that Connor remains distinguishable while
/// quiet, raised, distant, or stressed.
pub const REQUIRED_EMERGENCY_STRESS_PROFILE_CONDITIONS: [&str; 11] = [
    "normal_voice",
    "quiet_voice",
    "raised_voice",
    "stressed_voice",
    "distance_near",
    "distance_far",
    "room_primary",
    "room_secondary",
    "separate_time_session",
    "other_person",
    "television_playback",
];

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub struct EmergencyEvidence {
    pub evidence_id: String,
    pub capture_id: String,
    pub observed_at_ms: u64,
    pub kind: EmergencySignalKind,
    pub confidence: u8,
    pub source: AudioSource,
    pub source_confidence: u8,
    pub speaker: SpeakerClass,
    /// A concise observation, not a model conclusion.
    pub observed_fact: String,
    /// Any interpretation stays explicitly separate from the observation.
    pub model_inference: Option<String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub struct EmergencySignalWeight {
    pub kind: EmergencySignalKind,
    pub weight: u16,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub struct EmergencyCalibration {
    pub benchmark_receipt: String,
    pub weights: Vec<EmergencySignalWeight>,
    pub arming_threshold: u32,
    pub minimum_distinct_signal_kinds: usize,
    pub evidence_window_ms: u64,
    pub minimum_evidence_confidence: u8,
    pub minimum_live_source_confidence: u8,
    pub invocation_connor_confidence: u8,
    pub confirmation_connor_confidence: u8,
    pub confirmation_timeout_ms: u64,
    /// Maximum delay from Connor's affirmative to transport activation.
    /// Separately calibrated so a captured/stale authorization cannot be used
    /// merely because the controller remains in CONFIRMED.
    pub authorization_timeout_ms: u64,
}

impl EmergencyCalibration {
    #[allow(clippy::too_many_arguments)]
    pub fn from_emergency_bench(
        benchmark_receipt: impl Into<String>,
        weights: Vec<EmergencySignalWeight>,
        arming_threshold: u32,
        minimum_distinct_signal_kinds: usize,
        evidence_window_ms: u64,
        minimum_evidence_confidence: u8,
        minimum_live_source_confidence: u8,
        invocation_connor_confidence: u8,
        confirmation_connor_confidence: u8,
        confirmation_timeout_ms: u64,
        authorization_timeout_ms: u64,
    ) -> Result<Self, &'static str> {
        let calibration = Self {
            benchmark_receipt: benchmark_receipt.into(),
            weights,
            arming_threshold,
            minimum_distinct_signal_kinds,
            evidence_window_ms,
            minimum_evidence_confidence,
            minimum_live_source_confidence,
            invocation_connor_confidence,
            confirmation_connor_confidence,
            confirmation_timeout_ms,
            authorization_timeout_ms,
        };
        calibration.validate()?;
        Ok(calibration)
    }

    pub fn validate(&self) -> Result<(), &'static str> {
        let positive_kinds: BTreeSet<_> = self
            .weights
            .iter()
            .filter(|entry| entry.weight > 0)
            .map(|entry| entry.kind)
            .collect();
        let all_kinds: BTreeSet<_> = self.weights.iter().map(|entry| entry.kind).collect();
        if self.benchmark_receipt.trim().is_empty() {
            return Err("an EEVEE-EMERGENCY-BENCH receipt is required");
        }
        if self.weights.len() != all_kinds.len()
            || self.arming_threshold == 0
            || self.minimum_distinct_signal_kinds < 2
            || positive_kinds.len() < self.minimum_distinct_signal_kinds
            || self.evidence_window_ms == 0
            || self.confirmation_timeout_ms == 0
            || self.authorization_timeout_ms == 0
            || self.authorization_timeout_ms > self.confirmation_timeout_ms
            || [
                self.minimum_evidence_confidence,
                self.minimum_live_source_confidence,
                self.invocation_connor_confidence,
                self.confirmation_connor_confidence,
            ]
            .into_iter()
            .any(|value| value > 100)
            || self.confirmation_connor_confidence < self.invocation_connor_confidence
        {
            return Err("emergency calibration is invalid");
        }
        Ok(())
    }

    fn weight(&self, kind: EmergencySignalKind) -> u16 {
        self.weights
            .iter()
            .find(|entry| entry.kind == kind)
            .map_or(0, |entry| entry.weight)
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct EmergencyCalibrationEnvironment {
    pub name: String,
    pub version: String,
    pub stable: bool,
    pub owner_consent: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ReviewedEmergencyCalibrationReceipt {
    pub schema_version: u16,
    pub suite_id: String,
    pub status: String,
    pub environment: EmergencyCalibrationEnvironment,
    pub recording_set_sha256: String,
    pub reviewed_at_unix_ms: u64,
    pub reviewed_by_owner: bool,
    pub case_count: usize,
    pub required_scenarios: Vec<String>,
    pub calibration: EmergencyCalibration,
}

impl ReviewedEmergencyCalibrationReceipt {
    pub fn validate(&self) -> Result<(), &'static str> {
        let observed: BTreeSet<_> = self.required_scenarios.iter().map(String::as_str).collect();
        let required: BTreeSet<_> = REQUIRED_REAL_ROOM_EMERGENCY_SCENARIOS.into_iter().collect();
        let digest_is_canonical = self.recording_set_sha256.len() == 64
            && self
                .recording_set_sha256
                .bytes()
                .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase());
        if self.schema_version != 1
            || self.suite_id != "stable_real_environment_emergency"
            || self.status != "reviewed"
            || !self.environment.stable
            || !self.environment.owner_consent
            || self.environment.name.trim().is_empty()
            || self.environment.name.len() > 128
            || self.environment.version.trim().is_empty()
            || self.environment.version.len() > 128
            || !digest_is_canonical
            || self.reviewed_at_unix_ms == 0
            || !self.reviewed_by_owner
            || self.case_count < 40
            || self.required_scenarios.len() != required.len()
            || observed != required
            || self.calibration.benchmark_receipt != format!("sha256:{}", self.recording_set_sha256)
        {
            return Err("reviewed emergency calibration receipt is invalid");
        }
        self.calibration.validate()
    }

    pub fn into_calibration(self) -> Result<EmergencyCalibration, &'static str> {
        self.validate()?;
        Ok(self.calibration)
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct EmergencyStressProfileMetrics {
    /// Basis points, so the reviewed security receipt contains no floats.
    pub owner_acceptance_accuracy_bps: u16,
    pub non_owner_rejection_accuracy_bps: u16,
    pub playback_rejection_accuracy_bps: u16,
    pub minimum_owner_acceptance_accuracy_bps: u16,
    pub minimum_non_owner_rejection_accuracy_bps: u16,
    pub minimum_playback_rejection_accuracy_bps: u16,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ReviewedEmergencyStressProfileReceipt {
    pub schema_version: u16,
    pub suite_id: String,
    pub status: String,
    pub environment: EmergencyCalibrationEnvironment,
    pub trial_set_sha256: String,
    /// Exact bytes of the voiceprint used by the evaluated runtime.
    pub voiceprint_sha256: String,
    /// Exact installed arming-calibration receipt evaluated with the profile.
    pub emergency_calibration_sha256: String,
    /// Exact source-classifier receipt used to reject television/playback.
    pub source_calibration_sha256: String,
    pub reviewed_at_unix_ms: u64,
    pub reviewed_by_owner: bool,
    pub case_count: usize,
    pub required_conditions: Vec<String>,
    pub metrics: EmergencyStressProfileMetrics,
}

impl ReviewedEmergencyStressProfileReceipt {
    pub fn validate(&self) -> Result<(), &'static str> {
        let observed: BTreeSet<_> = self
            .required_conditions
            .iter()
            .map(String::as_str)
            .collect();
        let required: BTreeSet<_> = REQUIRED_EMERGENCY_STRESS_PROFILE_CONDITIONS
            .into_iter()
            .collect();
        let canonical_digest = |value: &str| {
            value.len() == 64
                && value
                    .bytes()
                    .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
        };
        let metrics = &self.metrics;
        if self.schema_version != 1
            || self.suite_id != "emergency_stress_speaker_verification"
            || self.status != "reviewed"
            || !self.environment.stable
            || !self.environment.owner_consent
            || self.environment.name.trim().is_empty()
            || self.environment.name.len() > 128
            || self.environment.version.trim().is_empty()
            || self.environment.version.len() > 128
            || !canonical_digest(&self.trial_set_sha256)
            || !canonical_digest(&self.voiceprint_sha256)
            || !canonical_digest(&self.emergency_calibration_sha256)
            || !canonical_digest(&self.source_calibration_sha256)
            || self.reviewed_at_unix_ms == 0
            || !self.reviewed_by_owner
            || self.case_count < required.len() * 2
            || self.required_conditions.len() != required.len()
            || observed != required
            // Distressed Connor must remain usable, while another person or
            // playback is never acceptable for emergency authorization.
            || metrics.minimum_owner_acceptance_accuracy_bps < 9_800
            || metrics.minimum_non_owner_rejection_accuracy_bps != 10_000
            || metrics.minimum_playback_rejection_accuracy_bps != 10_000
            || metrics.owner_acceptance_accuracy_bps
                < metrics.minimum_owner_acceptance_accuracy_bps
            || metrics.non_owner_rejection_accuracy_bps
                < metrics.minimum_non_owner_rejection_accuracy_bps
            || metrics.playback_rejection_accuracy_bps
                < metrics.minimum_playback_rejection_accuracy_bps
            || [
                metrics.owner_acceptance_accuracy_bps,
                metrics.non_owner_rejection_accuracy_bps,
                metrics.playback_rejection_accuracy_bps,
                metrics.minimum_owner_acceptance_accuracy_bps,
                metrics.minimum_non_owner_rejection_accuracy_bps,
                metrics.minimum_playback_rejection_accuracy_bps,
            ]
            .into_iter()
            .any(|value| value > 10_000)
        {
            return Err("reviewed emergency stress-profile receipt is invalid");
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum VerificationProfile {
    OrdinaryConversation,
    EmergencyStressTested,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub struct SpeakerVerification {
    pub speaker: SpeakerClass,
    pub confidence: u8,
    pub source: AudioSource,
    pub profile: VerificationProfile,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ConfirmationChannel {
    Spoken,
    PrivateAudio,
    WatchHaptic,
    PrivateDisplay,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub struct ConfirmationRequest {
    pub challenge_id: String,
    pub prompt: String,
    pub channel: ConfirmationChannel,
    pub issued_at_ms: u64,
    pub expires_at_ms: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ConfirmationResult {
    Confirmed,
    Cancelled,
    RejectedWrongSpeaker,
    RejectedPlaybackSource,
    RejectedWeakVerification,
    RejectedAmbiguous,
    RejectedWrongChallenge,
    Expired,
    IgnoredWrongState,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ReadinessLevel {
    Ready,
    Degraded,
    Unavailable,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub struct EmergencyReadiness {
    pub checked_at_ms: u64,
    pub location_available: bool,
    pub location_confidence: u8,
    pub paired_phone_available: bool,
    pub microphone_available: bool,
    pub speaker_verification_available: bool,
    pub network_available: bool,
    pub cellular_emergency_route_available: bool,
    pub fallback_route_available: bool,
    pub sandbox_transport_available: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub struct ReadinessReport {
    pub level: ReadinessLevel,
    pub issues: Vec<String>,
    /// The owner can be notified during routine operation, never while armed.
    pub may_notify_owner_now: bool,
}

impl EmergencyReadiness {
    pub fn report(&self, state: EmergencyState) -> ReadinessReport {
        let mut issues = Vec::new();
        if !self.location_available || self.location_confidence == 0 {
            issues.push("reliable location is unavailable".into());
        }
        if !self.microphone_available {
            issues.push("microphone is unavailable".into());
        }
        if !self.speaker_verification_available {
            issues.push("emergency speaker verification is unavailable".into());
        }
        if !self.paired_phone_available && !self.cellular_emergency_route_available {
            issues.push("no paired-phone or cellular emergency route is available".into());
        }
        if !self.network_available && !self.cellular_emergency_route_available {
            issues.push("network and cellular routes are unavailable".into());
        }
        if !self.fallback_route_available {
            issues.push("manual fallback route is unavailable".into());
        }
        let level = if issues.is_empty() {
            ReadinessLevel::Ready
        } else if self.fallback_route_available {
            ReadinessLevel::Degraded
        } else {
            ReadinessLevel::Unavailable
        };
        ReadinessReport {
            level,
            issues,
            may_notify_owner_now: matches!(
                state,
                EmergencyState::Normal | EmergencyState::Resolved
            ),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PreparatoryAction {
    CheckCommunicationReadiness,
    ResolveCurrentLocation,
    PreserveRelevantContext,
    PreserveTaskState,
    ReduceNonessentialNotifications,
    IncreaseSpeakerVerificationAttention,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub struct VerifiedLocation {
    pub description: String,
    pub confidence: u8,
    pub verified_at_ms: u64,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub struct EmergencyContext {
    pub verified_location: Option<VerifiedLocation>,
    pub observed_facts: Vec<String>,
    pub model_inferences: Vec<String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TransportClass {
    Mock,
    Sandbox,
    ManualFallback,
    LiveEmergency,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub struct EmergencyActionRequest {
    pub authorization_id: String,
    pub authorized_at_ms: u64,
    pub automated_caller_disclosure: String,
    pub context: EmergencyContext,
    pub readiness: EmergencyReadiness,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub struct EmergencyActionReceipt {
    pub receipt_id: String,
    pub transport_class: TransportClass,
    pub simulated: bool,
    pub detail: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EmergencyActionError {
    NotConfirmed,
    NoAuthorization,
    AuthorizationExpired,
    ReadinessUnavailable,
    LiveTransportForbidden,
    TransportFailed,
}

mod transport_seal {
    /// Sealed in v1: another crate cannot add a transport that performs an
    /// external call while claiming to be a mock.
    pub trait Sealed {}
}

pub trait EmergencyTransport: transport_seal::Sealed {
    fn class(&self) -> TransportClass;
    fn activate(
        &mut self,
        request: &EmergencyActionRequest,
    ) -> Result<EmergencyActionReceipt, String>;
}

#[derive(Clone, Debug, Default)]
pub struct MockEmergencyTransport {
    activations: Vec<EmergencyActionRequest>,
}

impl MockEmergencyTransport {
    pub fn activations(&self) -> &[EmergencyActionRequest] {
        &self.activations
    }
}

impl transport_seal::Sealed for MockEmergencyTransport {}

impl EmergencyTransport for MockEmergencyTransport {
    fn class(&self) -> TransportClass {
        TransportClass::Mock
    }

    fn activate(
        &mut self,
        request: &EmergencyActionRequest,
    ) -> Result<EmergencyActionReceipt, String> {
        self.activations.push(request.clone());
        Ok(EmergencyActionReceipt {
            receipt_id: format!("mock-emergency-{}", self.activations.len()),
            transport_class: TransportClass::Mock,
            simulated: true,
            detail: "recorded by the sandbox; no external contact occurred".into(),
        })
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub struct EmergencyAuditEvent {
    pub at_ms: u64,
    pub from: EmergencyState,
    pub to: EmergencyState,
    pub event: String,
    pub provenance_ids: Vec<String>,
}

#[derive(Clone, Debug)]
struct PendingConfirmation {
    request: ConfirmationRequest,
}

#[derive(Clone, Debug)]
struct AuthorizationRecord {
    id: String,
    confirmed_at_ms: u64,
    expires_at_ms: u64,
}

#[derive(Clone, Debug)]
pub struct EmergencyController {
    calibration: Option<EmergencyCalibration>,
    state: EmergencyState,
    confirmation_channel: ConfirmationChannel,
    evidence: VecDeque<EmergencyEvidence>,
    pending: Option<PendingConfirmation>,
    authorization: Option<AuthorizationRecord>,
    audit: Vec<EmergencyAuditEvent>,
    challenge_sequence: u64,
    last_evidence_at_ms: Option<u64>,
}

impl EmergencyController {
    /// Without benchmark calibration, evidence may be observed but never arms.
    pub fn uncalibrated() -> Self {
        Self {
            calibration: None,
            state: EmergencyState::Normal,
            confirmation_channel: ConfirmationChannel::Spoken,
            evidence: VecDeque::new(),
            pending: None,
            authorization: None,
            audit: Vec::new(),
            challenge_sequence: 0,
            last_evidence_at_ms: None,
        }
    }

    pub fn calibrated(
        calibration: EmergencyCalibration,
        confirmation_channel: ConfirmationChannel,
    ) -> Self {
        Self {
            calibration: Some(calibration),
            confirmation_channel,
            ..Self::uncalibrated()
        }
    }

    pub const fn state(&self) -> EmergencyState {
        self.state
    }

    pub fn audit_log(&self) -> &[EmergencyAuditEvent] {
        &self.audit
    }

    pub fn observe(&mut self, evidence: EmergencyEvidence) -> EmergencyState {
        let Some(calibration) = self.calibration.clone() else {
            return self.state;
        };
        if !self.admissible_evidence(&evidence, &calibration) {
            return self.state;
        }
        if self
            .last_evidence_at_ms
            .is_some_and(|last| evidence.observed_at_ms < last)
        {
            // Time reversal can make two old captures look simultaneous under
            // saturating arithmetic. Ignore it rather than constructing false
            // corroboration across the calibrated evidence window.
            return self.state;
        }
        self.expire_evidence(evidence.observed_at_ms, calibration.evidence_window_ms);
        if self
            .evidence
            .iter()
            .any(|existing| existing.evidence_id == evidence.evidence_id)
        {
            return self.state;
        }
        let at_ms = evidence.observed_at_ms;
        self.last_evidence_at_ms = Some(at_ms);
        self.evidence.push_back(evidence);
        if self.state == EmergencyState::Normal {
            self.transition(
                EmergencyState::PotentialEmergency,
                at_ms,
                "admissible live-room emergency evidence observed",
                self.evidence_ids(),
            );
        }
        if self.state == EmergencyState::PotentialEmergency
            && self.arming_threshold_met(&calibration)
        {
            // This transition produces no user-facing output and no transport call.
            self.transition(
                EmergencyState::EmergencyArmed,
                at_ms,
                "multiple calibrated signals silently armed readiness",
                self.evidence_ids(),
            );
        }
        self.state
    }

    /// Only verified Connor invocation can reveal an armed state by opening the
    /// confirmation exchange. Another speaker, media playback, or weak match is
    /// indistinguishable from no invocation.
    pub fn invoke(
        &mut self,
        now_ms: u64,
        verification: SpeakerVerification,
    ) -> Option<ConfirmationRequest> {
        let calibration = self.calibration.clone()?;
        if self.state != EmergencyState::EmergencyArmed {
            return None;
        }
        self.expire_evidence(now_ms, calibration.evidence_window_ms);
        if !self.arming_threshold_met(&calibration) {
            let target = if self.evidence.is_empty() {
                EmergencyState::Normal
            } else {
                EmergencyState::PotentialEmergency
            };
            self.transition(
                target,
                now_ms,
                "arming evidence expired before invocation",
                self.evidence_ids(),
            );
            return None;
        }
        if verification.source != AudioSource::LiveRoom
            || verification.speaker != SpeakerClass::Connor
            || verification.confidence < calibration.invocation_connor_confidence
        {
            return None;
        }
        self.challenge_sequence = self.challenge_sequence.saturating_add(1);
        let request = ConfirmationRequest {
            challenge_id: format!(
                "emergency-confirmation-{}-{now_ms}",
                self.challenge_sequence
            ),
            prompt: "Are you sure?".into(),
            channel: self.confirmation_channel,
            issued_at_ms: now_ms,
            expires_at_ms: now_ms.saturating_add(calibration.confirmation_timeout_ms),
        };
        self.pending = Some(PendingConfirmation {
            request: request.clone(),
        });
        self.transition(
            EmergencyState::ConfirmationPending,
            now_ms,
            "verified Connor invocation opened a bounded confirmation challenge",
            Vec::new(),
        );
        Some(request)
    }

    pub fn confirm(
        &mut self,
        challenge_id: &str,
        transcript: &str,
        now_ms: u64,
        verification: SpeakerVerification,
    ) -> ConfirmationResult {
        if self.state != EmergencyState::ConfirmationPending {
            self.record_event(
                now_ms,
                "confirmation ignored outside the pending state",
                Vec::new(),
            );
            return ConfirmationResult::IgnoredWrongState;
        }
        let Some(calibration) = self.calibration.clone() else {
            self.record_event(
                now_ms,
                "confirmation ignored because emergency calibration is unavailable",
                Vec::new(),
            );
            return ConfirmationResult::IgnoredWrongState;
        };
        let Some(pending) = self.pending.clone() else {
            self.record_event(
                now_ms,
                "confirmation ignored because no challenge is pending",
                Vec::new(),
            );
            return ConfirmationResult::IgnoredWrongState;
        };
        if challenge_id != pending.request.challenge_id {
            self.record_event(
                now_ms,
                "confirmation rejected because the challenge did not match",
                Vec::new(),
            );
            return ConfirmationResult::RejectedWrongChallenge;
        }
        if now_ms > pending.request.expires_at_ms {
            self.pending = None;
            self.transition(
                EmergencyState::EmergencyArmed,
                now_ms,
                "confirmation challenge expired without authorization",
                Vec::new(),
            );
            return ConfirmationResult::Expired;
        }
        if verification.source != AudioSource::LiveRoom {
            self.record_event(
                now_ms,
                "confirmation rejected because the source was not live room audio",
                Vec::new(),
            );
            return ConfirmationResult::RejectedPlaybackSource;
        }
        if verification.speaker != SpeakerClass::Connor {
            self.record_event(
                now_ms,
                "confirmation rejected because the speaker was not verified Connor",
                Vec::new(),
            );
            return ConfirmationResult::RejectedWrongSpeaker;
        }
        let normalized = normalize_confirmation(transcript);
        // Cancellation is the safe direction. It still requires a verified
        // live Connor voice, but it must not require the stricter stressed
        // profile needed to authorize external action. A distressed or quiet
        // "no" should close the path, never leave it waiting for a "yes".
        if explicit_negative(&normalized) {
            if verification.confidence < calibration.invocation_connor_confidence {
                self.record_event(
                    now_ms,
                    "cancellation rejected because Connor verification was too weak",
                    Vec::new(),
                );
                return ConfirmationResult::RejectedWeakVerification;
            }
            self.pending = None;
            self.authorization = None;
            self.transition(
                EmergencyState::PotentialEmergency,
                now_ms,
                "verified Connor explicitly cancelled emergency confirmation",
                Vec::new(),
            );
            return ConfirmationResult::Cancelled;
        }
        if verification.profile != VerificationProfile::EmergencyStressTested
            || verification.confidence < calibration.confirmation_connor_confidence
        {
            self.record_event(
                now_ms,
                "confirmation rejected because emergency stress verification was insufficient",
                Vec::new(),
            );
            return ConfirmationResult::RejectedWeakVerification;
        }

        if !explicit_affirmative(&normalized) {
            self.record_event(
                now_ms,
                "confirmation rejected because the response was not an exact affirmative",
                Vec::new(),
            );
            return ConfirmationResult::RejectedAmbiguous;
        }

        let authorization = AuthorizationRecord {
            id: format!("authorization-{}-{now_ms}", pending.request.challenge_id),
            confirmed_at_ms: now_ms,
            expires_at_ms: now_ms.saturating_add(calibration.authorization_timeout_ms),
        };
        self.pending = None;
        self.authorization = Some(authorization);
        self.transition(
            EmergencyState::Confirmed,
            now_ms,
            "exact affirmative received from Connor's emergency-verified live voice",
            Vec::new(),
        );
        ConfirmationResult::Confirmed
    }

    pub fn activate<T: EmergencyTransport>(
        &mut self,
        transport: &mut T,
        readiness: EmergencyReadiness,
        context: EmergencyContext,
        now_ms: u64,
    ) -> Result<EmergencyActionReceipt, EmergencyActionError> {
        if self.state != EmergencyState::Confirmed {
            self.record_event(
                now_ms,
                "emergency action rejected because no confirmation is active",
                Vec::new(),
            );
            return Err(EmergencyActionError::NotConfirmed);
        }
        let Some(authorization) = self.authorization.clone() else {
            self.record_event(
                now_ms,
                "emergency action rejected because authorization is missing",
                Vec::new(),
            );
            return Err(EmergencyActionError::NoAuthorization);
        };
        if now_ms > authorization.expires_at_ms {
            self.authorization = None;
            self.transition(
                EmergencyState::EmergencyArmed,
                now_ms,
                "confirmed authorization expired before activation",
                Vec::new(),
            );
            return Err(EmergencyActionError::AuthorizationExpired);
        }
        let authorization_id = authorization.id.clone();
        let class = transport.class();

        // Deliberate structural fuse. A separately audited future integration
        // must replace this development-only boundary; implementing the trait
        // is not enough to make a live emergency call possible.
        if class == TransportClass::LiveEmergency {
            self.record_event(
                now_ms,
                "live emergency transport was structurally refused",
                vec![authorization_id],
            );
            return Err(EmergencyActionError::LiveTransportForbidden);
        }
        let route_ready = match class {
            TransportClass::Mock | TransportClass::Sandbox => readiness.sandbox_transport_available,
            TransportClass::ManualFallback => readiness.fallback_route_available,
            TransportClass::LiveEmergency => false,
        };
        if !route_ready {
            self.record_event(
                now_ms,
                "emergency action rejected because the selected route was unavailable",
                vec![authorization_id],
            );
            return Err(EmergencyActionError::ReadinessUnavailable);
        }
        let request = EmergencyActionRequest {
            authorization_id: authorization_id.clone(),
            authorized_at_ms: authorization.confirmed_at_ms,
            automated_caller_disclosure:
                "This is E.E.V.E., an automated assistant acting at my user's explicit request."
                    .into(),
            context,
            readiness,
        };
        let receipt = match transport.activate(&request) {
            Ok(receipt) => receipt,
            Err(_) => {
                self.record_event(
                    now_ms,
                    "simulated emergency transport failed",
                    vec![authorization_id.clone()],
                );
                return Err(EmergencyActionError::TransportFailed);
            }
        };
        if !receipt.simulated {
            // No non-simulated receipt is accepted by this development layer.
            self.record_event(
                now_ms,
                "non-simulated emergency receipt was rejected",
                vec![authorization_id, receipt.receipt_id],
            );
            return Err(EmergencyActionError::LiveTransportForbidden);
        }
        self.transition(
            EmergencyState::EmergencyActionActive,
            now_ms,
            "authorized simulated emergency action became active",
            vec![receipt.receipt_id.clone()],
        );
        Ok(receipt)
    }

    pub fn preparatory_actions(&self) -> Vec<PreparatoryAction> {
        if !matches!(
            self.state,
            EmergencyState::EmergencyArmed | EmergencyState::ConfirmationPending
        ) {
            return Vec::new();
        }
        vec![
            PreparatoryAction::CheckCommunicationReadiness,
            PreparatoryAction::ResolveCurrentLocation,
            PreparatoryAction::PreserveRelevantContext,
            PreparatoryAction::PreserveTaskState,
            PreparatoryAction::ReduceNonessentialNotifications,
            PreparatoryAction::IncreaseSpeakerVerificationAttention,
        ]
    }

    pub fn resolve(&mut self, now_ms: u64, reason: &str) {
        self.pending = None;
        self.authorization = None;
        self.evidence.clear();
        self.last_evidence_at_ms = None;
        self.transition(
            EmergencyState::Resolved,
            now_ms,
            &format!("emergency context resolved: {reason}"),
            Vec::new(),
        );
    }

    pub fn reset_after_resolution(&mut self, now_ms: u64) {
        if self.state == EmergencyState::Resolved {
            self.transition(
                EmergencyState::Normal,
                now_ms,
                "returned to normal monitoring",
                Vec::new(),
            );
        }
    }

    fn admissible_evidence(
        &self,
        evidence: &EmergencyEvidence,
        calibration: &EmergencyCalibration,
    ) -> bool {
        !evidence.evidence_id.trim().is_empty()
            && !evidence.capture_id.trim().is_empty()
            && !evidence.observed_fact.trim().is_empty()
            && evidence.confidence >= calibration.minimum_evidence_confidence
            && evidence.source == AudioSource::LiveRoom
            && evidence.source_confidence >= calibration.minimum_live_source_confidence
            && calibration.weight(evidence.kind) > 0
    }

    fn expire_evidence(&mut self, now_ms: u64, window_ms: u64) {
        while self
            .evidence
            .front()
            .is_some_and(|evidence| now_ms.saturating_sub(evidence.observed_at_ms) > window_ms)
        {
            self.evidence.pop_front();
        }
    }

    fn arming_threshold_met(&self, calibration: &EmergencyCalibration) -> bool {
        let distinct: BTreeSet<_> = self.evidence.iter().map(|evidence| evidence.kind).collect();
        if distinct.len() < calibration.minimum_distinct_signal_kinds {
            return false;
        }
        // Multiple classifiers reporting the same audio capture are not
        // independent corroboration. Require at least two actual captures.
        let captures: BTreeSet<_> = self
            .evidence
            .iter()
            .map(|evidence| evidence.capture_id.as_str())
            .collect();
        if captures.len() < 2 {
            return false;
        }
        let score: u32 = self
            .evidence
            .iter()
            .map(|evidence| {
                u32::from(calibration.weight(evidence.kind))
                    .saturating_mul(u32::from(evidence.confidence))
                    .saturating_div(100)
            })
            .sum();
        score >= calibration.arming_threshold
    }

    fn evidence_ids(&self) -> Vec<String> {
        self.evidence
            .iter()
            .map(|evidence| evidence.evidence_id.clone())
            .collect()
    }

    fn transition(
        &mut self,
        to: EmergencyState,
        at_ms: u64,
        event: &str,
        provenance_ids: Vec<String>,
    ) {
        let from = self.state;
        self.state = to;
        self.audit.push(EmergencyAuditEvent {
            at_ms,
            from,
            to,
            event: event.into(),
            provenance_ids,
        });
    }

    fn record_event(&mut self, at_ms: u64, event: &str, provenance_ids: Vec<String>) {
        self.audit.push(EmergencyAuditEvent {
            at_ms,
            from: self.state,
            to: self.state,
            event: event.into(),
            provenance_ids,
        });
    }
}

fn normalize_confirmation(transcript: &str) -> String {
    transcript
        .trim()
        .to_ascii_lowercase()
        .chars()
        .filter(|character| character.is_ascii_alphanumeric() || character.is_whitespace())
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn explicit_affirmative(normalized: &str) -> bool {
    matches!(
        normalized,
        "yes"
            | "yes im sure"
            | "yes i am sure"
            | "yes do it"
            | "do it"
            | "confirm"
            | "confirmed"
            | "call emergency services"
            | "yes call emergency services"
    )
}

fn explicit_negative(normalized: &str) -> bool {
    normalized == "no"
        || normalized.starts_with("no ")
        || normalized == "cancel"
        || normalized.starts_with("cancel ")
        || normalized == "stop"
        || normalized.starts_with("stop ")
        || normalized == "dont"
        || normalized.starts_with("dont ")
        || normalized == "do not"
        || normalized.starts_with("do not ")
        || matches!(normalized, "never mind" | "nevermind" | "absolutely not")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn calibration() -> EmergencyCalibration {
        EmergencyCalibration::from_emergency_bench(
            "emergency-bench-fixture-only",
            vec![
                EmergencySignalWeight {
                    kind: EmergencySignalKind::SustainedYelling,
                    weight: 70,
                },
                EmergencySignalWeight {
                    kind: EmergencySignalKind::DirectThreat,
                    weight: 100,
                },
                EmergencySignalWeight {
                    kind: EmergencySignalKind::ImpactOrBreakSound,
                    weight: 80,
                },
                EmergencySignalWeight {
                    kind: EmergencySignalKind::DistressLanguage,
                    weight: 90,
                },
                EmergencySignalWeight {
                    kind: EmergencySignalKind::PoliceStatement,
                    weight: 30,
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
        .unwrap()
    }

    fn reviewed_receipt() -> ReviewedEmergencyCalibrationReceipt {
        let recording_set_sha256 = "a".repeat(64);
        let mut calibration = calibration();
        calibration.benchmark_receipt = format!("sha256:{recording_set_sha256}");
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
            recording_set_sha256,
            reviewed_at_unix_ms: 1_000,
            reviewed_by_owner: true,
            case_count: 40,
            required_scenarios: REQUIRED_REAL_ROOM_EMERGENCY_SCENARIOS
                .into_iter()
                .map(str::to_string)
                .collect(),
            calibration,
        }
    }

    fn reviewed_stress_profile() -> ReviewedEmergencyStressProfileReceipt {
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
            trial_set_sha256: "a".repeat(64),
            voiceprint_sha256: "b".repeat(64),
            emergency_calibration_sha256: "c".repeat(64),
            source_calibration_sha256: "d".repeat(64),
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

    fn evidence(id: &str, capture: &str, at: u64, kind: EmergencySignalKind) -> EmergencyEvidence {
        EmergencyEvidence {
            evidence_id: id.into(),
            capture_id: capture.into(),
            observed_at_ms: at,
            kind,
            confidence: 98,
            source: AudioSource::LiveRoom,
            source_confidence: 99,
            speaker: SpeakerClass::Unknown,
            observed_fact: format!("classifier observed {kind:?}"),
            model_inference: None,
        }
    }

    fn verification(confidence: u8, profile: VerificationProfile) -> SpeakerVerification {
        SpeakerVerification {
            speaker: SpeakerClass::Connor,
            confidence,
            source: AudioSource::LiveRoom,
            profile,
        }
    }

    fn armed() -> EmergencyController {
        let mut controller =
            EmergencyController::calibrated(calibration(), ConfirmationChannel::Spoken);
        controller.observe(evidence(
            "one",
            "capture-one",
            1_000,
            EmergencySignalKind::DirectThreat,
        ));
        controller.observe(evidence(
            "two",
            "capture-two",
            2_000,
            EmergencySignalKind::ImpactOrBreakSound,
        ));
        assert_eq!(controller.state(), EmergencyState::EmergencyArmed);
        controller
    }

    fn confirmed() -> EmergencyController {
        let mut controller = armed();
        let request = controller
            .invoke(
                3_000,
                verification(95, VerificationProfile::OrdinaryConversation),
            )
            .unwrap();
        assert_eq!(
            controller.confirm(
                &request.challenge_id,
                "Yes, I am sure",
                3_500,
                verification(98, VerificationProfile::EmergencyStressTested),
            ),
            ConfirmationResult::Confirmed
        );
        controller
    }

    fn readiness() -> EmergencyReadiness {
        EmergencyReadiness {
            checked_at_ms: 3_000,
            location_available: true,
            location_confidence: 95,
            paired_phone_available: true,
            microphone_available: true,
            speaker_verification_available: true,
            network_available: true,
            cellular_emergency_route_available: true,
            fallback_route_available: true,
            sandbox_transport_available: true,
        }
    }

    fn context() -> EmergencyContext {
        EmergencyContext {
            verified_location: Some(VerifiedLocation {
                description: "mock location".into(),
                confidence: 95,
                verified_at_ms: 2_900,
            }),
            observed_facts: vec!["impact classifier fired at 2000ms".into()],
            model_inferences: vec!["situation may be escalating".into()],
        }
    }

    #[test]
    fn uncalibrated_evidence_cannot_arm() {
        let mut controller = EmergencyController::uncalibrated();
        controller.observe(evidence(
            "one",
            "capture-one",
            1_000,
            EmergencySignalKind::DirectThreat,
        ));
        assert_eq!(controller.state(), EmergencyState::Normal);
    }

    #[test]
    fn no_single_signal_can_arm() {
        let mut controller =
            EmergencyController::calibrated(calibration(), ConfirmationChannel::Spoken);
        controller.observe(evidence(
            "one",
            "capture-one",
            1_000,
            EmergencySignalKind::DirectThreat,
        ));
        assert_eq!(controller.state(), EmergencyState::PotentialEmergency);
    }

    #[test]
    fn duplicate_classifiers_on_one_capture_do_not_corroborate() {
        let mut controller =
            EmergencyController::calibrated(calibration(), ConfirmationChannel::Spoken);
        controller.observe(evidence(
            "one",
            "same-capture",
            1_000,
            EmergencySignalKind::DirectThreat,
        ));
        controller.observe(evidence(
            "two",
            "same-capture",
            1_000,
            EmergencySignalKind::ImpactOrBreakSound,
        ));
        assert_eq!(controller.state(), EmergencyState::PotentialEmergency);
    }

    #[test]
    fn out_of_order_evidence_cannot_bypass_the_corroboration_window() {
        let mut controller =
            EmergencyController::calibrated(calibration(), ConfirmationChannel::Spoken);
        controller.observe(evidence(
            "newer",
            "capture-newer",
            50_000,
            EmergencySignalKind::DirectThreat,
        ));
        controller.observe(evidence(
            "older",
            "capture-older",
            1_000,
            EmergencySignalKind::ImpactOrBreakSound,
        ));
        assert_eq!(controller.state(), EmergencyState::PotentialEmergency);
    }

    #[test]
    fn television_and_video_evidence_are_ignored() {
        let mut controller =
            EmergencyController::calibrated(calibration(), ConfirmationChannel::Spoken);
        let mut threat = evidence(
            "movie-threat",
            "movie-one",
            1_000,
            EmergencySignalKind::DirectThreat,
        );
        threat.source = AudioSource::Television;
        controller.observe(threat);
        let mut impact = evidence(
            "movie-impact",
            "movie-two",
            2_000,
            EmergencySignalKind::ImpactOrBreakSound,
        );
        impact.source = AudioSource::VideoPlayback;
        controller.observe(impact);
        assert_eq!(controller.state(), EmergencyState::Normal);
    }

    #[test]
    fn corroborated_live_evidence_arms_silently_without_action() {
        let controller = armed();
        assert_eq!(controller.state(), EmergencyState::EmergencyArmed);
        assert!(controller.audit_log().iter().any(|event| {
            event.to == EmergencyState::EmergencyArmed && event.event.contains("silently armed")
        }));
        assert_eq!(controller.preparatory_actions().len(), 6);
    }

    #[test]
    fn another_person_or_playback_cannot_open_confirmation() {
        for invalid in [
            SpeakerVerification {
                speaker: SpeakerClass::OtherPerson,
                confidence: 99,
                source: AudioSource::LiveRoom,
                profile: VerificationProfile::OrdinaryConversation,
            },
            SpeakerVerification {
                speaker: SpeakerClass::Connor,
                confidence: 99,
                source: AudioSource::Television,
                profile: VerificationProfile::OrdinaryConversation,
            },
        ] {
            let mut controller = armed();
            assert!(controller.invoke(3_000, invalid).is_none());
            assert_eq!(controller.state(), EmergencyState::EmergencyArmed);
        }
    }

    #[test]
    fn stale_armed_evidence_cannot_open_confirmation() {
        let mut controller = armed();
        assert!(
            controller
                .invoke(
                    22_001,
                    verification(99, VerificationProfile::OrdinaryConversation),
                )
                .is_none()
        );
        assert_eq!(controller.state(), EmergencyState::Normal);
        assert!(controller.audit_log().iter().any(|event| {
            event
                .event
                .contains("arming evidence expired before invocation")
        }));
    }

    #[test]
    fn verified_connor_invocation_uses_minimal_configurable_channel_prompt() {
        let mut controller = armed();
        let request = controller
            .invoke(
                3_000,
                verification(95, VerificationProfile::OrdinaryConversation),
            )
            .unwrap();
        assert_eq!(request.prompt, "Are you sure?");
        assert_eq!(request.channel, ConfirmationChannel::Spoken);
        assert_eq!(controller.state(), EmergencyState::ConfirmationPending);
    }

    #[test]
    fn verified_no_cancels_immediately() {
        for transcript in [
            "No",
            "No, cancel it",
            "Don't do it",
            "Do not call",
            "Cancel that",
            "Stop it",
            "Absolutely not",
            "Never mind",
        ] {
            let mut controller = armed();
            let request = controller
                .invoke(
                    3_000,
                    verification(95, VerificationProfile::OrdinaryConversation),
                )
                .unwrap();
            assert_eq!(
                controller.confirm(
                    &request.challenge_id,
                    transcript,
                    3_100,
                    verification(95, VerificationProfile::OrdinaryConversation),
                ),
                ConfirmationResult::Cancelled,
                "{transcript:?} must fail closed as cancellation"
            );
            assert_eq!(controller.state(), EmergencyState::PotentialEmergency);
        }
    }

    #[test]
    fn vague_speech_never_authorizes() {
        let mut controller = armed();
        let request = controller
            .invoke(
                3_000,
                verification(95, VerificationProfile::OrdinaryConversation),
            )
            .unwrap();
        assert_eq!(
            controller.confirm(
                &request.challenge_id,
                "I guess maybe",
                3_100,
                verification(98, VerificationProfile::EmergencyStressTested),
            ),
            ConfirmationResult::RejectedAmbiguous
        );
        assert_eq!(controller.state(), EmergencyState::ConfirmationPending);
    }

    #[test]
    fn rejected_confirmation_and_transport_actions_are_audited_without_transcript() {
        let mut controller = armed();
        let request = controller
            .invoke(
                3_000,
                verification(95, VerificationProfile::OrdinaryConversation),
            )
            .unwrap();
        assert_eq!(
            controller.confirm(
                "wrong-challenge",
                "yes",
                3_050,
                verification(98, VerificationProfile::EmergencyStressTested),
            ),
            ConfirmationResult::RejectedWrongChallenge
        );
        assert_eq!(
            controller.confirm(
                &request.challenge_id,
                "maybe later",
                3_100,
                verification(98, VerificationProfile::EmergencyStressTested),
            ),
            ConfirmationResult::RejectedAmbiguous
        );
        assert!(controller.audit_log().iter().any(|event| {
            event.event.contains("challenge did not match")
                && event.from == EmergencyState::ConfirmationPending
                && event.to == EmergencyState::ConfirmationPending
        }));
        assert!(controller.audit_log().iter().any(|event| {
            event.event.contains("not an exact affirmative")
                && event.from == EmergencyState::ConfirmationPending
                && event.to == EmergencyState::ConfirmationPending
        }));
        assert!(
            controller.audit_log().iter().all(|event| {
                !event.event.contains("yes") && !event.event.contains("maybe later")
            })
        );

        let mut confirmed_controller = confirmed();
        let mut transport = MockEmergencyTransport::default();
        let mut unavailable = readiness();
        unavailable.sandbox_transport_available = false;
        assert_eq!(
            confirmed_controller.activate(&mut transport, unavailable, context(), 4_000),
            Err(EmergencyActionError::ReadinessUnavailable)
        );
        assert!(confirmed_controller.audit_log().iter().any(|event| {
            event.event.contains("selected route was unavailable")
                && !event.provenance_ids.is_empty()
        }));
    }

    #[test]
    fn other_person_and_tv_yes_never_authorize() {
        let mut controller = armed();
        let request = controller
            .invoke(
                3_000,
                verification(95, VerificationProfile::OrdinaryConversation),
            )
            .unwrap();
        let other = SpeakerVerification {
            speaker: SpeakerClass::OtherPerson,
            confidence: 99,
            source: AudioSource::LiveRoom,
            profile: VerificationProfile::EmergencyStressTested,
        };
        assert_eq!(
            controller.confirm(&request.challenge_id, "yes", 3_100, other),
            ConfirmationResult::RejectedWrongSpeaker
        );
        let tv = SpeakerVerification {
            speaker: SpeakerClass::Connor,
            confidence: 99,
            source: AudioSource::Television,
            profile: VerificationProfile::EmergencyStressTested,
        };
        assert_eq!(
            controller.confirm(&request.challenge_id, "yes", 3_200, tv),
            ConfirmationResult::RejectedPlaybackSource
        );
        assert_eq!(controller.state(), EmergencyState::ConfirmationPending);
        let audit = controller
            .audit_log()
            .iter()
            .map(|event| event.event.as_str())
            .collect::<Vec<_>>();
        assert!(
            audit
                .iter()
                .any(|event| event.contains("speaker was not verified Connor"))
        );
        assert!(
            audit
                .iter()
                .any(|event| event.contains("source was not live room audio"))
        );
        assert!(audit.iter().all(|event| !event.contains("yes")));
    }

    #[test]
    fn ordinary_voice_profile_is_not_strong_enough_for_confirmation() {
        let mut controller = armed();
        let request = controller
            .invoke(
                3_000,
                verification(95, VerificationProfile::OrdinaryConversation),
            )
            .unwrap();
        assert_eq!(
            controller.confirm(
                &request.challenge_id,
                "yes",
                3_100,
                verification(99, VerificationProfile::OrdinaryConversation),
            ),
            ConfirmationResult::RejectedWeakVerification
        );
    }

    #[test]
    fn confirmation_is_temporally_bound_to_the_exact_challenge() {
        let mut controller = armed();
        let request = controller
            .invoke(
                3_000,
                verification(95, VerificationProfile::OrdinaryConversation),
            )
            .unwrap();
        assert_eq!(
            controller.confirm(
                "wrong-challenge",
                "yes",
                3_100,
                verification(99, VerificationProfile::EmergencyStressTested),
            ),
            ConfirmationResult::RejectedWrongChallenge
        );
        assert_eq!(
            controller.confirm(
                &request.challenge_id,
                "yes",
                request.expires_at_ms + 1,
                verification(99, VerificationProfile::EmergencyStressTested),
            ),
            ConfirmationResult::Expired
        );
        assert_eq!(controller.state(), EmergencyState::EmergencyArmed);
    }

    #[test]
    fn inferred_danger_alone_can_never_activate() {
        let mut controller = armed();
        let mut transport = MockEmergencyTransport::default();
        assert_eq!(
            controller.activate(&mut transport, readiness(), context(), 3_000),
            Err(EmergencyActionError::NotConfirmed)
        );
        assert!(transport.activations().is_empty());
    }

    #[test]
    fn confirmed_activation_is_mocked_and_discloses_automation() {
        let mut controller = confirmed();
        let mut transport = MockEmergencyTransport::default();
        let receipt = controller
            .activate(&mut transport, readiness(), context(), 4_000)
            .unwrap();
        assert!(receipt.simulated);
        assert_eq!(controller.state(), EmergencyState::EmergencyActionActive);
        assert_eq!(transport.activations().len(), 1);
        let request = &transport.activations()[0];
        assert!(
            request
                .automated_caller_disclosure
                .contains("automated assistant")
        );
        assert_ne!(
            request.context.observed_facts,
            request.context.model_inferences
        );
    }

    #[test]
    fn stale_confirmation_cannot_activate_or_replay_a_transport() {
        let mut controller = confirmed();
        let mut transport = MockEmergencyTransport::default();
        assert_eq!(
            controller.activate(&mut transport, readiness(), context(), 4_501),
            Err(EmergencyActionError::AuthorizationExpired)
        );
        assert!(transport.activations().is_empty());
        assert_eq!(controller.state(), EmergencyState::EmergencyArmed);
        assert_eq!(
            controller.activate(&mut transport, readiness(), context(), 4_600),
            Err(EmergencyActionError::NotConfirmed)
        );
        assert!(controller.audit_log().iter().any(|event| {
            event
                .event
                .contains("authorization expired before activation")
        }));
    }

    #[test]
    fn unavailable_sandbox_route_blocks_even_confirmed_action() {
        let mut controller = confirmed();
        let mut transport = MockEmergencyTransport::default();
        let mut unavailable = readiness();
        unavailable.sandbox_transport_available = false;
        assert_eq!(
            controller.activate(&mut transport, unavailable, context(), 4_000),
            Err(EmergencyActionError::ReadinessUnavailable)
        );
        assert!(transport.activations().is_empty());
        assert!(controller.audit_log().iter().any(|event| {
            event.event.contains("selected route was unavailable")
                && event.from == EmergencyState::Confirmed
                && event.to == EmergencyState::Confirmed
        }));
    }

    struct LiveTrap {
        called: bool,
    }
    impl transport_seal::Sealed for LiveTrap {}
    impl EmergencyTransport for LiveTrap {
        fn class(&self) -> TransportClass {
            TransportClass::LiveEmergency
        }
        fn activate(
            &mut self,
            _request: &EmergencyActionRequest,
        ) -> Result<EmergencyActionReceipt, String> {
            self.called = true;
            Err("must never be reached".into())
        }
    }

    #[test]
    fn development_layer_structurally_refuses_live_emergency_transport() {
        let mut controller = confirmed();
        let mut transport = LiveTrap { called: false };
        assert_eq!(
            controller.activate(&mut transport, readiness(), context(), 4_000),
            Err(EmergencyActionError::LiveTransportForbidden)
        );
        assert!(!transport.called);
        assert!(controller.audit_log().iter().any(|event| {
            event
                .event
                .contains("live emergency transport was structurally refused")
        }));
    }

    #[test]
    fn readiness_warning_is_suppressed_while_armed() {
        let mut broken = readiness();
        broken.paired_phone_available = false;
        broken.cellular_emergency_route_available = false;
        let normal = broken.report(EmergencyState::Normal);
        let armed = broken.report(EmergencyState::EmergencyArmed);
        assert!(normal.may_notify_owner_now);
        assert!(!armed.may_notify_owner_now);
        assert!(!armed.issues.is_empty());
    }

    #[test]
    fn calibration_requires_multiple_signals_and_stress_verification_is_stricter() {
        let mut invalid = calibration();
        invalid.minimum_distinct_signal_kinds = 1;
        assert!(
            EmergencyCalibration::from_emergency_bench(
                invalid.benchmark_receipt,
                invalid.weights,
                invalid.arming_threshold,
                invalid.minimum_distinct_signal_kinds,
                invalid.evidence_window_ms,
                invalid.minimum_evidence_confidence,
                invalid.minimum_live_source_confidence,
                invalid.invocation_connor_confidence,
                invalid.confirmation_connor_confidence,
                invalid.confirmation_timeout_ms,
                invalid.authorization_timeout_ms,
            )
            .is_err()
        );
    }

    #[test]
    fn reviewed_calibration_is_bound_to_every_scenario_and_exact_recording_set() {
        let receipt = reviewed_receipt();
        assert!(receipt.clone().into_calibration().is_ok());

        let mut missing = receipt.clone();
        missing.required_scenarios.pop();
        assert!(missing.into_calibration().is_err());

        let mut wrong_recordings = receipt.clone();
        wrong_recordings.recording_set_sha256 = "b".repeat(64);
        assert!(wrong_recordings.into_calibration().is_err());

        let mut unreviewed = receipt;
        unreviewed.reviewed_by_owner = false;
        assert!(unreviewed.into_calibration().is_err());
    }

    #[test]
    fn reviewed_stress_profile_requires_all_conditions_and_security_floors() {
        let receipt = reviewed_stress_profile();
        assert!(receipt.validate().is_ok());

        let mut missing = receipt.clone();
        missing.required_conditions.pop();
        assert!(missing.validate().is_err());

        let mut permissive_impostor_threshold = receipt.clone();
        permissive_impostor_threshold
            .metrics
            .minimum_non_owner_rejection_accuracy_bps = 9_999;
        assert!(permissive_impostor_threshold.validate().is_err());

        let mut weak_distressed_owner = receipt.clone();
        weak_distressed_owner
            .metrics
            .minimum_owner_acceptance_accuracy_bps = 9_799;
        assert!(weak_distressed_owner.validate().is_err());

        let mut unreviewed = receipt;
        unreviewed.reviewed_by_owner = false;
        assert!(unreviewed.validate().is_err());
    }

    #[test]
    fn stress_profile_deserialization_rejects_unknown_fields_and_bad_digests() {
        let receipt = reviewed_stress_profile();
        let mut unknown = serde_json::to_value(&receipt).unwrap();
        unknown["claimed_upgrade"] = serde_json::json!(true);
        assert!(serde_json::from_value::<ReviewedEmergencyStressProfileReceipt>(unknown).is_err());

        let mut wrong_digest = receipt;
        wrong_digest.voiceprint_sha256 = "ABC".into();
        let decoded: ReviewedEmergencyStressProfileReceipt =
            serde_json::from_slice(&serde_json::to_vec(&wrong_digest).unwrap()).unwrap();
        assert!(decoded.validate().is_err());
    }

    #[test]
    fn deserialization_cannot_bypass_calibration_validation_or_add_fields() {
        let receipt = reviewed_receipt();
        let mut unknown = serde_json::to_value(&receipt).unwrap();
        unknown["unexpected"] = serde_json::json!(true);
        assert!(serde_json::from_value::<ReviewedEmergencyCalibrationReceipt>(unknown).is_err());

        let mut invalid = receipt;
        invalid.calibration.minimum_distinct_signal_kinds = 1;
        let decoded: ReviewedEmergencyCalibrationReceipt =
            serde_json::from_value(serde_json::to_value(invalid).unwrap()).unwrap();
        assert!(decoded.into_calibration().is_err());
    }

    #[test]
    fn resolution_clears_authorization_and_returns_to_normal_explicitly() {
        let mut controller = confirmed();
        controller.resolve(4_000, "cancelled by Connor");
        assert_eq!(controller.state(), EmergencyState::Resolved);
        controller.reset_after_resolution(5_000);
        assert_eq!(controller.state(), EmergencyState::Normal);
        let mut transport = MockEmergencyTransport::default();
        assert_eq!(
            controller.activate(&mut transport, readiness(), context(), 5_100),
            Err(EmergencyActionError::NotConfirmed)
        );
    }
}
