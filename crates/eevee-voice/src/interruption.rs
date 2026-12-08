//! Low-latency conversational control.
//!
//! This layer decides *when* Eevee may react. It never invents substantive
//! content and it never becomes another assistant. Thresholds are accepted only
//! with an evaluation receipt so guessed constants cannot quietly become the
//! production social policy.

use std::collections::{BTreeSet, VecDeque};

use serde::{Deserialize, Serialize};

use crate::awareness::{AudioSource, ParticipationState, SpeakerClass};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ReflexDecision {
    KeepListening,
    Acknowledge,
    WaitForPause,
    SoftInterrupt,
    ImmediateInterrupt,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub struct InterruptionSignals {
    pub urgency: u8,
    pub confidence: u8,
    pub consequence_of_waiting: u8,
    pub expected_helpfulness: u8,
    pub uncertainty: u8,
    pub conversational_disruption: u8,
}

impl InterruptionSignals {
    fn valid(self) -> bool {
        [
            self.urgency,
            self.confidence,
            self.consequence_of_waiting,
            self.expected_helpfulness,
            self.uncertainty,
            self.conversational_disruption,
        ]
        .into_iter()
        .all(|value| value <= 100)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub struct ScoreWeights {
    pub urgency: u16,
    pub confidence: u16,
    pub consequence_of_waiting: u16,
    pub expected_helpfulness: u16,
    pub uncertainty: u16,
    pub conversational_disruption: u16,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct InterruptionCalibration {
    pub benchmark_receipt: String,
    pub weights: ScoreWeights,
    pub acknowledge_threshold: i32,
    pub soft_interrupt_threshold: i32,
    pub immediate_interrupt_threshold: i32,
    pub recent_interruption_window_ms: u64,
    pub recent_interruption_penalty: i32,
    pub micro_response_cooldown_ms: u64,
    pub barge_in_connor_confidence: u8,
}

impl InterruptionCalibration {
    #[allow(clippy::too_many_arguments)]
    pub fn from_voice_bench(
        benchmark_receipt: impl Into<String>,
        weights: ScoreWeights,
        acknowledge_threshold: i32,
        soft_interrupt_threshold: i32,
        immediate_interrupt_threshold: i32,
        recent_interruption_window_ms: u64,
        recent_interruption_penalty: i32,
        micro_response_cooldown_ms: u64,
        barge_in_connor_confidence: u8,
    ) -> Result<Self, &'static str> {
        let benchmark_receipt = benchmark_receipt.into();
        if benchmark_receipt.trim().is_empty() {
            return Err("an EEVEE-VOICE-BENCH receipt is required");
        }
        if acknowledge_threshold > soft_interrupt_threshold
            || soft_interrupt_threshold > immediate_interrupt_threshold
        {
            return Err("interruption thresholds must be monotonic");
        }
        if recent_interruption_window_ms == 0
            || recent_interruption_penalty < 0
            || micro_response_cooldown_ms == 0
            || barge_in_connor_confidence > 100
        {
            return Err("interruption calibration is out of range");
        }
        let weight_values = [
            weights.urgency,
            weights.confidence,
            weights.consequence_of_waiting,
            weights.expected_helpfulness,
            weights.uncertainty,
            weights.conversational_disruption,
        ];
        if weight_values.into_iter().any(|weight| weight == 0)
            || weight_values.into_iter().map(u32::from).sum::<u32>() != 100
        {
            return Err("interruption weights must be positive and normalized to 100");
        }
        let calibration = Self {
            benchmark_receipt,
            weights,
            acknowledge_threshold,
            soft_interrupt_threshold,
            immediate_interrupt_threshold,
            recent_interruption_window_ms,
            recent_interruption_penalty,
            micro_response_cooldown_ms,
            barge_in_connor_confidence,
        };
        calibration.validate()?;
        Ok(calibration)
    }

    pub fn validate(&self) -> Result<(), &'static str> {
        if self.benchmark_receipt.trim().is_empty()
            || self.acknowledge_threshold > self.soft_interrupt_threshold
            || self.soft_interrupt_threshold > self.immediate_interrupt_threshold
            || self.recent_interruption_window_ms == 0
            || self.recent_interruption_penalty < 0
            || self.micro_response_cooldown_ms == 0
            || self.barge_in_connor_confidence > 100
            || {
                let weights = [
                    self.weights.urgency,
                    self.weights.confidence,
                    self.weights.consequence_of_waiting,
                    self.weights.expected_helpfulness,
                    self.weights.uncertainty,
                    self.weights.conversational_disruption,
                ];
                weights.into_iter().any(|weight| weight == 0)
                    || weights.into_iter().map(u32::from).sum::<u32>() != 100
            }
        {
            return Err("interruption calibration is invalid");
        }
        Ok(())
    }
}

pub const REQUIRED_REAL_ROOM_INTERRUPTION_SCENARIOS: [&str; 13] = [
    "ordinary_disagreement",
    "hesitation_mid_sentence",
    "thinking_pause",
    "false_interruption_temptation",
    "justified_soft_interruption",
    "justified_immediate_interruption",
    "protected_branch_destructive_intent",
    "production_data_destructive_intent",
    "destructive_action_negation",
    "destructive_action_discussion",
    "recent_interruption_penalty",
    "sparse_micro_response",
    "connor_barge_in",
];

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct InterruptionCalibrationEnvironment {
    pub name: String,
    pub version: String,
    pub stable: bool,
    pub owner_consent: bool,
}

/// Owner-reviewed real-room evidence is the only way arbitrary score numbers
/// become a production social policy. Simulation can exercise the controller,
/// but it cannot authorize an installed operating point.
#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ReviewedInterruptionCalibrationReceipt {
    pub schema_version: u16,
    pub suite_id: String,
    pub status: String,
    pub environment: InterruptionCalibrationEnvironment,
    pub recording_set_sha256: String,
    pub acceptance_sha256: String,
    pub trial_set_sha256: String,
    pub derivation_sha256: String,
    pub reviewed_at_unix_ms: u64,
    pub reviewed_by_owner: bool,
    pub case_count: usize,
    pub required_scenarios: Vec<String>,
    pub calibration: InterruptionCalibration,
}

impl ReviewedInterruptionCalibrationReceipt {
    pub fn into_calibration(self) -> Result<InterruptionCalibration, &'static str> {
        let observed: BTreeSet<_> = self.required_scenarios.iter().map(String::as_str).collect();
        let required: BTreeSet<_> = REQUIRED_REAL_ROOM_INTERRUPTION_SCENARIOS
            .into_iter()
            .collect();
        if self.schema_version != 1
            || self.suite_id != "stable_real_environment_voice"
            || self.status != "reviewed"
            || !self.environment.stable
            || !self.environment.owner_consent
            || self.environment.name.trim().is_empty()
            || self.environment.name.len() > 128
            || self.environment.version.trim().is_empty()
            || !canonical_sha256(&self.recording_set_sha256)
            || !canonical_sha256(&self.acceptance_sha256)
            || !canonical_sha256(&self.trial_set_sha256)
            || !canonical_sha256(&self.derivation_sha256)
            || self.reviewed_at_unix_ms == 0
            || !self.reviewed_by_owner
            || self.case_count < 2 * REQUIRED_REAL_ROOM_INTERRUPTION_SCENARIOS.len()
            || observed != required
            || self.calibration.benchmark_receipt != format!("sha256:{}", self.acceptance_sha256)
        {
            return Err("reviewed interruption calibration receipt is invalid");
        }
        self.calibration.validate()?;
        Ok(self.calibration)
    }
}

fn canonical_sha256(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub struct ReflexContext {
    pub now_ms: u64,
    pub participation: ParticipationState,
    pub connor_mid_sentence: bool,
    pub pause_available: bool,
    pub substantive_request_pending: bool,
    pub micro_response_would_be_relevant: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub struct InterruptionDecision {
    pub action: ReflexDecision,
    pub score: Option<i32>,
    pub recent_interruption_penalty: i32,
    pub reason: &'static str,
}

#[derive(Clone, Debug, Default)]
pub struct ReflexController {
    calibration: Option<InterruptionCalibration>,
    recent_interruptions: VecDeque<u64>,
    last_micro_response_ms: Option<u64>,
}

impl ReflexController {
    /// No calibration means no interruptions. This is the production-safe
    /// default while real-room benchmark evidence is absent.
    pub fn uncalibrated() -> Self {
        Self::default()
    }

    pub fn calibrated(calibration: InterruptionCalibration) -> Self {
        Self {
            calibration: Some(calibration),
            recent_interruptions: VecDeque::new(),
            last_micro_response_ms: None,
        }
    }

    pub fn evaluate(
        &mut self,
        signals: InterruptionSignals,
        context: ReflexContext,
    ) -> InterruptionDecision {
        let Some(calibration) = self.calibration.clone() else {
            return InterruptionDecision {
                action: ReflexDecision::KeepListening,
                score: None,
                recent_interruption_penalty: 0,
                reason: "interruption thresholds have no real-room benchmark receipt",
            };
        };
        if !signals.valid() {
            return InterruptionDecision {
                action: ReflexDecision::KeepListening,
                score: None,
                recent_interruption_penalty: 0,
                reason: "interruption signals were out of range",
            };
        }
        if context.participation == ParticipationState::EmergencyArmed {
            return InterruptionDecision {
                action: ReflexDecision::KeepListening,
                score: None,
                recent_interruption_penalty: 0,
                reason: "emergency arming is silent and owns its separate confirmation protocol",
            };
        }
        self.expire_penalties(context.now_ms, calibration.recent_interruption_window_ms);
        let penalty = i32::try_from(self.recent_interruptions.len())
            .unwrap_or(i32::MAX)
            .saturating_mul(calibration.recent_interruption_penalty);
        let weighted = |value: u8, weight: u16| {
            i32::from(value)
                .saturating_mul(i32::from(weight))
                .saturating_div(100)
        };
        let score = weighted(signals.urgency, calibration.weights.urgency)
            .saturating_add(weighted(signals.confidence, calibration.weights.confidence))
            .saturating_add(weighted(
                signals.consequence_of_waiting,
                calibration.weights.consequence_of_waiting,
            ))
            .saturating_add(weighted(
                signals.expected_helpfulness,
                calibration.weights.expected_helpfulness,
            ))
            .saturating_sub(weighted(
                signals.uncertainty,
                calibration.weights.uncertainty,
            ))
            .saturating_sub(weighted(
                signals.conversational_disruption,
                calibration.weights.conversational_disruption,
            ))
            .saturating_sub(penalty);

        let (action, reason) = if score >= calibration.immediate_interrupt_threshold {
            (
                ReflexDecision::ImmediateInterrupt,
                "verified cost of waiting clears the immediate threshold",
            )
        } else if score >= calibration.soft_interrupt_threshold {
            if context.connor_mid_sentence && !context.pause_available {
                (
                    ReflexDecision::WaitForPause,
                    "intervention is useful but can wait for the next pause",
                )
            } else {
                (
                    ReflexDecision::SoftInterrupt,
                    "intervention clears the soft threshold at a usable pause",
                )
            }
        } else if score >= calibration.acknowledge_threshold
            && context.micro_response_would_be_relevant
            && !context.substantive_request_pending
            && matches!(
                context.participation,
                ParticipationState::Addressed | ParticipationState::Invited
            )
            && self.micro_response_cooldown_clear(
                context.now_ms,
                calibration.micro_response_cooldown_ms,
            )
        {
            self.last_micro_response_ms = Some(context.now_ms);
            (
                ReflexDecision::Acknowledge,
                "a sparse acknowledgment is relevant inside an invited exchange",
            )
        } else {
            (
                ReflexDecision::KeepListening,
                "usefulness does not clear the calibrated social cost",
            )
        };
        InterruptionDecision {
            action,
            score: Some(score),
            recent_interruption_penalty: penalty,
            reason,
        }
    }

    pub fn record_interruption(&mut self, at_ms: u64) {
        self.recent_interruptions.push_back(at_ms);
    }

    pub fn barge_in_confidence(&self) -> Option<u8> {
        self.calibration
            .as_ref()
            .map(|calibration| calibration.barge_in_connor_confidence)
    }

    fn expire_penalties(&mut self, now_ms: u64, window_ms: u64) {
        while self
            .recent_interruptions
            .front()
            .is_some_and(|at| now_ms.saturating_sub(*at) > window_ms)
        {
            self.recent_interruptions.pop_front();
        }
    }

    fn micro_response_cooldown_clear(&self, now_ms: u64, cooldown_ms: u64) -> bool {
        self.last_micro_response_ms
            .is_none_or(|last| now_ms.saturating_sub(last) >= cooldown_ms)
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub struct PlaybackState {
    pub turn_id: String,
    pub generation: u64,
    pub total_audio_bytes: usize,
    pub played_audio_bytes: usize,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub struct BargeInEvidence {
    pub speech_confirmed_by_local_vad: bool,
    pub speaker: SpeakerClass,
    pub speaker_confidence: u8,
    pub source: AudioSource,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub enum BargeInAction {
    KeepSpeaking,
    StopTts {
        turn_id: String,
        playback_generation: u64,
        unheard_from_audio_byte: usize,
    },
}

#[derive(Clone, Debug, Default)]
pub struct BargeInController {
    generation: u64,
    playback: Option<PlaybackState>,
}

impl BargeInController {
    pub fn begin_playback(&mut self, turn_id: impl Into<String>, total_audio_bytes: usize) -> u64 {
        self.generation = self.generation.saturating_add(1);
        self.playback = Some(PlaybackState {
            turn_id: turn_id.into(),
            generation: self.generation,
            total_audio_bytes,
            played_audio_bytes: 0,
        });
        self.generation
    }

    pub fn mark_played(&mut self, generation: u64, played_audio_bytes: usize) {
        if let Some(playback) = self.playback.as_mut()
            && playback.generation == generation
        {
            playback.played_audio_bytes = played_audio_bytes.min(playback.total_audio_bytes);
        }
    }

    pub fn observe(
        &mut self,
        evidence: BargeInEvidence,
        required_connor_confidence: u8,
    ) -> BargeInAction {
        let confirmed_connor = evidence.speech_confirmed_by_local_vad
            && evidence.source == AudioSource::LiveRoom
            && evidence.speaker == SpeakerClass::Connor
            && evidence.speaker_confidence >= required_connor_confidence;
        if !confirmed_connor {
            return BargeInAction::KeepSpeaking;
        }
        let Some(playback) = self.playback.take() else {
            return BargeInAction::KeepSpeaking;
        };
        self.generation = self.generation.saturating_add(1);
        BargeInAction::StopTts {
            turn_id: playback.turn_id,
            playback_generation: playback.generation,
            unheard_from_audio_byte: playback.played_audio_bytes,
        }
    }

    pub fn finish(&mut self, generation: u64) {
        if self
            .playback
            .as_ref()
            .is_some_and(|playback| playback.generation == generation)
        {
            self.playback = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn calibration() -> InterruptionCalibration {
        InterruptionCalibration::from_voice_bench(
            "voice-bench-fixture-only",
            ScoreWeights {
                urgency: 20,
                confidence: 15,
                consequence_of_waiting: 20,
                expected_helpfulness: 15,
                uncertainty: 15,
                conversational_disruption: 15,
            },
            10,
            35,
            60,
            60_000,
            30,
            10_000,
            90,
        )
        .unwrap()
    }

    fn context(now_ms: u64) -> ReflexContext {
        ReflexContext {
            now_ms,
            participation: ParticipationState::ObserveOnly,
            connor_mid_sentence: true,
            pause_available: false,
            substantive_request_pending: false,
            micro_response_would_be_relevant: false,
        }
    }

    #[test]
    fn uncalibrated_controller_never_interrupts() {
        let mut controller = ReflexController::uncalibrated();
        let decision = controller.evaluate(
            InterruptionSignals {
                urgency: 100,
                confidence: 100,
                consequence_of_waiting: 100,
                expected_helpfulness: 100,
                uncertainty: 0,
                conversational_disruption: 0,
            },
            context(1_000),
        );
        assert_eq!(decision.action, ReflexDecision::KeepListening);
        assert_eq!(decision.score, None);
    }

    #[test]
    fn ordinary_disagreement_stays_silent() {
        let mut controller = ReflexController::calibrated(calibration());
        let decision = controller.evaluate(
            InterruptionSignals {
                urgency: 10,
                confidence: 70,
                consequence_of_waiting: 5,
                expected_helpfulness: 30,
                uncertainty: 40,
                conversational_disruption: 80,
            },
            context(1_000),
        );
        assert_eq!(decision.action, ReflexDecision::KeepListening);
    }

    #[test]
    fn useful_nonurgent_intervention_waits_for_a_pause() {
        let mut controller = ReflexController::calibrated(calibration());
        let decision = controller.evaluate(
            InterruptionSignals {
                urgency: 70,
                confidence: 95,
                consequence_of_waiting: 70,
                expected_helpfulness: 90,
                uncertainty: 5,
                conversational_disruption: 20,
            },
            context(1_000),
        );
        assert_eq!(decision.action, ReflexDecision::WaitForPause);
    }

    #[test]
    fn high_consequence_can_interrupt_immediately() {
        let mut controller = ReflexController::calibrated(calibration());
        let decision = controller.evaluate(
            InterruptionSignals {
                urgency: 100,
                confidence: 100,
                consequence_of_waiting: 100,
                expected_helpfulness: 100,
                uncertainty: 0,
                conversational_disruption: 10,
            },
            context(1_000),
        );
        assert_eq!(decision.action, ReflexDecision::ImmediateInterrupt);
    }

    #[test]
    fn emergency_armed_state_suppresses_even_an_immediate_reflex() {
        let mut controller = ReflexController::calibrated(calibration());
        let mut armed = context(1_000);
        armed.participation = ParticipationState::EmergencyArmed;
        let decision = controller.evaluate(
            InterruptionSignals {
                urgency: 100,
                confidence: 100,
                consequence_of_waiting: 100,
                expected_helpfulness: 100,
                uncertainty: 0,
                conversational_disruption: 0,
            },
            armed,
        );
        assert_eq!(decision.action, ReflexDecision::KeepListening);
        assert_eq!(decision.score, None);
    }

    #[test]
    fn recent_interruptions_raise_the_effective_threshold() {
        let mut controller = ReflexController::calibrated(calibration());
        let signals = InterruptionSignals {
            urgency: 70,
            confidence: 95,
            consequence_of_waiting: 70,
            expected_helpfulness: 90,
            uncertainty: 5,
            conversational_disruption: 20,
        };
        let first = controller.evaluate(signals, context(1_000));
        controller.record_interruption(1_000);
        controller.record_interruption(2_000);
        let later = controller.evaluate(signals, context(3_000));
        assert!(later.score.unwrap() < first.score.unwrap());
        assert_eq!(later.recent_interruption_penalty, 60);
    }

    #[test]
    fn micro_responses_are_sparse_and_only_inside_an_exchange() {
        let mut controller = ReflexController::calibrated(calibration());
        let signals = InterruptionSignals {
            urgency: 25,
            confidence: 90,
            consequence_of_waiting: 10,
            expected_helpfulness: 65,
            uncertainty: 5,
            conversational_disruption: 5,
        };
        let mut invited = context(20_000);
        invited.participation = ParticipationState::Invited;
        invited.connor_mid_sentence = false;
        invited.pause_available = true;
        invited.micro_response_would_be_relevant = true;
        assert_eq!(
            controller.evaluate(signals, invited).action,
            ReflexDecision::Acknowledge
        );
        invited.now_ms += 500;
        assert_eq!(
            controller.evaluate(signals, invited).action,
            ReflexDecision::KeepListening
        );
    }

    #[test]
    fn confirmed_connor_barge_in_stops_and_marks_unheard_audio() {
        let mut controller = BargeInController::default();
        let generation = controller.begin_playback("turn-7", 10_000);
        controller.mark_played(generation, 3_500);
        let action = controller.observe(
            BargeInEvidence {
                speech_confirmed_by_local_vad: true,
                speaker: SpeakerClass::Connor,
                speaker_confidence: 98,
                source: AudioSource::LiveRoom,
            },
            90,
        );
        assert_eq!(
            action,
            BargeInAction::StopTts {
                turn_id: "turn-7".into(),
                playback_generation: generation,
                unheard_from_audio_byte: 3_500,
            }
        );
    }

    #[test]
    fn cough_tv_and_other_speaker_do_not_stop_tts() {
        for evidence in [
            BargeInEvidence {
                speech_confirmed_by_local_vad: false,
                speaker: SpeakerClass::Connor,
                speaker_confidence: 99,
                source: AudioSource::LiveRoom,
            },
            BargeInEvidence {
                speech_confirmed_by_local_vad: true,
                speaker: SpeakerClass::Connor,
                speaker_confidence: 99,
                source: AudioSource::Television,
            },
            BargeInEvidence {
                speech_confirmed_by_local_vad: true,
                speaker: SpeakerClass::OtherPerson,
                speaker_confidence: 99,
                source: AudioSource::LiveRoom,
            },
        ] {
            let mut controller = BargeInController::default();
            controller.begin_playback("turn", 100);
            assert_eq!(
                controller.observe(evidence, 90),
                BargeInAction::KeepSpeaking
            );
        }
    }

    #[test]
    fn calibration_requires_a_receipt_and_monotonic_thresholds() {
        assert!(
            InterruptionCalibration::from_voice_bench(
                "",
                ScoreWeights {
                    urgency: 1,
                    confidence: 0,
                    consequence_of_waiting: 0,
                    expected_helpfulness: 0,
                    uncertainty: 0,
                    conversational_disruption: 0,
                },
                1,
                2,
                3,
                1,
                0,
                1,
                90,
            )
            .is_err()
        );
        let mut invalid = calibration();
        invalid.soft_interrupt_threshold = invalid.immediate_interrupt_threshold + 1;
        assert!(
            InterruptionCalibration::from_voice_bench(
                invalid.benchmark_receipt,
                invalid.weights,
                invalid.acknowledge_threshold,
                invalid.soft_interrupt_threshold,
                invalid.immediate_interrupt_threshold,
                invalid.recent_interruption_window_ms,
                invalid.recent_interruption_penalty,
                invalid.micro_response_cooldown_ms,
                invalid.barge_in_connor_confidence,
            )
            .is_err()
        );
    }

    #[test]
    fn installed_calibration_requires_owner_reviewed_real_room_scenarios() {
        let digest = "a".repeat(64);
        let mut calibrated = calibration();
        calibrated.benchmark_receipt = format!("sha256:{digest}");
        let receipt = ReviewedInterruptionCalibrationReceipt {
            schema_version: 1,
            suite_id: "stable_real_environment_voice".into(),
            status: "reviewed".into(),
            environment: InterruptionCalibrationEnvironment {
                name: "Connor room fixture".into(),
                version: "v1".into(),
                stable: true,
                owner_consent: true,
            },
            recording_set_sha256: digest.clone(),
            acceptance_sha256: digest.clone(),
            trial_set_sha256: digest.clone(),
            derivation_sha256: digest,
            reviewed_at_unix_ms: 1,
            reviewed_by_owner: true,
            case_count: 2 * REQUIRED_REAL_ROOM_INTERRUPTION_SCENARIOS.len(),
            required_scenarios: REQUIRED_REAL_ROOM_INTERRUPTION_SCENARIOS
                .iter()
                .map(ToString::to_string)
                .collect(),
            calibration: calibrated,
        };
        assert!(receipt.clone().into_calibration().is_ok());
        let mut invalid_trial_digest = receipt.clone();
        invalid_trial_digest.trial_set_sha256 = "A".repeat(64);
        assert!(invalid_trial_digest.into_calibration().is_err());
        let mut invalid_derivation_digest = receipt.clone();
        invalid_derivation_digest.derivation_sha256 = "not-a-derivation".into();
        assert!(invalid_derivation_digest.into_calibration().is_err());
        let mut unreviewed = receipt;
        unreviewed.reviewed_by_owner = false;
        assert!(unreviewed.into_calibration().is_err());
    }
}
