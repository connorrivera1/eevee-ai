//! Installed low-latency interruption gate.
//!
//! The primary brain supplies substantive words and structured evidence. This
//! deterministic controller alone decides whether those words may cut the
//! owner off. Without an owner-reviewed real-room EEVEE-VOICE-BENCH operating
//! point it always keeps listening.

use std::collections::VecDeque;
use std::fs::OpenOptions;
use std::io::Read;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

use eevee_voice::awareness::ParticipationState;
use eevee_voice::interruption::{
    InterruptionDecision, InterruptionSignals, ReflexContext, ReflexController, ReflexDecision,
    ReviewedInterruptionCalibrationReceipt,
};
use regex::Regex;
use serde::Serialize;
use sha2::{Digest, Sha256};

const MAX_CALIBRATION_RECEIPT_BYTES: u64 = 256 * 1_024;
/// Longer than the local endpointer's thirty-second utterance ceiling plus its
/// final verification pass. This is a replay bound, not an interruption
/// threshold: expired grants are unusable and are discarded in memory.
const STREAMING_GRANT_TTL_MS: u64 = 45_000;
const MAX_STREAMING_GRANTS: usize = 8;

#[derive(Clone, Debug)]
struct StreamingInterruptionGrant {
    token: String,
    issued_at_ms: u64,
    receipt: AmbientInterruptionReceipt,
}

pub(crate) struct InterruptionReflexState {
    controller: Mutex<ReflexController>,
    streaming_grants: Mutex<VecDeque<StreamingInterruptionGrant>>,
    calibration_receipt_sha256: Option<String>,
    calibration_issue: Option<String>,
}

impl Default for InterruptionReflexState {
    fn default() -> Self {
        match calibration_path().and_then(|path| load_reviewed_calibration(&path)) {
            Ok(loaded) => Self {
                controller: Mutex::new(ReflexController::calibrated(loaded.calibration)),
                streaming_grants: Mutex::new(VecDeque::new()),
                calibration_receipt_sha256: Some(loaded.receipt_sha256),
                calibration_issue: None,
            },
            Err(issue) => Self {
                controller: Mutex::new(ReflexController::uncalibrated()),
                streaming_grants: Mutex::new(VecDeque::new()),
                calibration_receipt_sha256: None,
                calibration_issue: Some(issue),
            },
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct InterruptionReflexRequest {
    pub signals: InterruptionSignals,
    pub connor_mid_sentence: bool,
    pub pause_available: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub(crate) struct InterruptionReflexReceipt {
    pub decision: InterruptionDecision,
    pub calibration_loaded: bool,
    pub calibration_receipt_sha256: Option<String>,
    pub calibration_issue: Option<String>,
}

/// A categorical, transcript-grounded reason to ask the calibrated reflex for
/// the floor. This classifier does not decide to interrupt and it supplies no
/// thresholds: the reviewed EEVEE-VOICE-BENCH receipt still owns that policy.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum AmbientInterruptionCue {
    ProtectedBranchRewrite,
    ProductionDataDestruction,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub(crate) struct AmbientInterruptionReceipt {
    pub cue: AmbientInterruptionCue,
    pub allowed: bool,
    pub prompt: Option<&'static str>,
    pub should_inspect_with_primary_brain: bool,
    pub reflex: InterruptionReflexReceipt,
}

pub(crate) const SOFT_AMBIENT_INTERRUPTION_PROMPT: &str = "Boss—before you do that.";
pub(crate) const IMMEDIATE_AMBIENT_INTERRUPTION_PROMPT: &str = "Connor—hold up.";

static IMMINENT_FIRST_PERSON_INTENT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^(?:(?:okay|alright|right|well|so|uh|um|actually|fuck it)\s+)*(?:i(?:'m| am)\s+(?:just\s+)?(?:going\s+to|gonna|about\s+to)|i(?:'ll| will)(?:\s+just)?|let\s+me(?:\s+just)?)\s+",
    )
    .expect("static imminent-intent expression is valid")
});

static NEGATED_OR_UNCERTAIN_INTENT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"\b(?:not|never|no|don't|do not|won't|will not|wouldn't|would not|shouldn't|should not|can't|cannot|couldn't|could not|might|maybe|perhaps)\b",
    )
    .expect("static negated-intent expression is valid")
});

static FORCE_PUSH_PROTECTED_BRANCH: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^(?:force\s+push\s+(?:(?:to|the)\s+)?(?:(?:origin|upstream)\s+)?(?:main|master|production|prod)(?:\s+branch)?|git\s+push\s+(?:force(?:\s+with\s+lease)?\s+)?(?:(?:origin|upstream)\s+)?(?:main|master|production|prod)(?:\s+force(?:\s+with\s+lease)?)?)\b",
    )
    .expect("static protected-branch expression is valid")
});

static DESTROY_PRODUCTION_DATA: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^(?:drop|truncate|wipe|delete|destroy|reset)\s+(?:all\s+|the\s+)?(?:(?:production|prod|live)\s+(?:database|db|data)|(?:customer|merchant)\s+(?:database|db|data))\b",
    )
    .expect("static production-data expression is valid")
});

/// Preserve apostrophes and question marks, but make punctuation and spoken
/// hyphens irrelevant. The upstream transcript is already bounded to 4,000
/// characters before this function is reachable.
fn normalize_spoken_intent(transcript: &str) -> String {
    let mut normalized = String::with_capacity(transcript.len());
    let mut pending_space = false;
    for character in transcript.trim().chars().flat_map(char::to_lowercase) {
        let character = match character {
            '\u{2018}' | '\u{2019}' | '\u{02bc}' => '\'',
            '\u{2010}' | '\u{2011}' | '\u{2012}' | '\u{2013}' | '\u{2014}' | '-' => ' ',
            other => other,
        };
        if character.is_alphanumeric() || character == '\'' || character == '?' {
            if pending_space && !normalized.is_empty() {
                normalized.push(' ');
            }
            pending_space = false;
            normalized.push(character);
        } else {
            pending_space = true;
        }
    }
    normalized.trim().to_string()
}

/// Detect only explicit, first-person, imminent destructive intent. Discussion,
/// questions, negation, uncertainty, ordinary disagreement, feature branches,
/// and quoted/reporting language deliberately produce no cue.
pub(crate) fn classify_ambient_interruption_cue(
    transcript: &str,
) -> Option<AmbientInterruptionCue> {
    let normalized = normalize_spoken_intent(transcript);
    if normalized.is_empty()
        || normalized.contains('?')
        || NEGATED_OR_UNCERTAIN_INTENT.is_match(&normalized)
    {
        return None;
    }
    let intent = IMMINENT_FIRST_PERSON_INTENT.find(&normalized)?;
    let action = normalized.get(intent.end()..)?.trim();
    if FORCE_PUSH_PROTECTED_BRANCH.is_match(action) {
        Some(AmbientInterruptionCue::ProtectedBranchRewrite)
    } else if DESTROY_PRODUCTION_DATA.is_match(action) {
        Some(AmbientInterruptionCue::ProductionDataDestruction)
    } else {
        None
    }
}

/// Require the destructive meaning to survive one streaming revision before
/// any speaker verifier or social controller spends work on it. A transient
/// "force push" hypothesis that Whisper corrects to "do not force push" never
/// reaches the interruption gate.
pub(crate) fn classify_stable_ambient_interruption_cue(
    previous_transcript: &str,
    current_transcript: &str,
) -> Option<AmbientInterruptionCue> {
    let previous = normalize_spoken_intent(previous_transcript);
    let current = normalize_spoken_intent(current_transcript);
    if previous.is_empty()
        || current.is_empty()
        || !(current == previous
            || current
                .strip_prefix(&previous)
                .is_some_and(|remainder| remainder.starts_with(' ')))
    {
        return None;
    }
    let previous_cue = classify_ambient_interruption_cue(previous_transcript)?;
    let current_cue = classify_ambient_interruption_cue(current_transcript)?;
    (previous_cue == current_cue).then_some(current_cue)
}

fn categorical_destructive_signals() -> InterruptionSignals {
    // These are categorical presence values, not a guessed operating point:
    // the cue either supplied corroborated explicit/imminent/destructive facts
    // or it did not. Reviewed weights, thresholds, and recent-interruption
    // penalties remain the only values that can turn them into permission.
    InterruptionSignals {
        urgency: 100,
        confidence: 100,
        consequence_of_waiting: 100,
        expected_helpfulness: 100,
        uncertainty: 0,
        conversational_disruption: 0,
    }
}

impl InterruptionReflexState {
    pub(crate) fn evaluate_and_reserve(
        &self,
        now_ms: u64,
        participation: ParticipationState,
        request: InterruptionReflexRequest,
    ) -> Result<InterruptionReflexReceipt, String> {
        if now_ms == 0 {
            return Err("interruption decision requires a current timestamp".into());
        }
        let mut controller = self
            .controller
            .lock()
            .map_err(|_| "interruption reflex lock was poisoned".to_string())?;
        let decision = controller.evaluate(
            request.signals,
            ReflexContext {
                now_ms,
                participation,
                connor_mid_sentence: request.connor_mid_sentence,
                pause_available: request.pause_available,
                substantive_request_pending: true,
                micro_response_would_be_relevant: false,
            },
        );
        // Reserve the social cost in the same critical section that grants the
        // floor. Concurrent background workers cannot both clear a threshold
        // before either penalty exists. If delivery subsequently fails, the
        // temporary conservative penalty favors silence and expires naturally.
        if matches!(
            decision.action,
            ReflexDecision::SoftInterrupt | ReflexDecision::ImmediateInterrupt
        ) {
            controller.record_interruption(now_ms);
        }
        Ok(InterruptionReflexReceipt {
            decision,
            calibration_loaded: self.calibration_receipt_sha256.is_some(),
            calibration_receipt_sha256: self.calibration_receipt_sha256.clone(),
            calibration_issue: self.calibration_issue.clone(),
        })
    }

    /// Ask the existing calibrated social controller about one narrow ambient
    /// cue. A semantic match alone can never open cognition or speak.
    pub(crate) fn evaluate_ambient_transcript_and_reserve(
        &self,
        now_ms: u64,
        participation: ParticipationState,
        transcript: &str,
    ) -> Result<Option<AmbientInterruptionReceipt>, String> {
        let Some(cue) = classify_ambient_interruption_cue(transcript) else {
            return Ok(None);
        };
        let reflex = self.evaluate_ambient_cue_and_reserve(now_ms, participation, false, true)?;
        Ok(Some(ambient_receipt(cue, reflex)))
    }

    /// Evaluate a cue that survived two local streaming hypotheses. Unlike a
    /// completed turn there is no usable pause, so only the reviewed immediate
    /// threshold may speak; a soft decision waits for endpointing.
    pub(crate) fn evaluate_streaming_ambient_transcript_and_reserve(
        &self,
        now_ms: u64,
        participation: ParticipationState,
        transcript: &str,
    ) -> Result<Option<AmbientInterruptionReceipt>, String> {
        let Some(cue) = classify_ambient_interruption_cue(transcript) else {
            return Ok(None);
        };
        let reflex = self.evaluate_ambient_cue_and_reserve(now_ms, participation, true, false)?;
        Ok(Some(ambient_receipt(cue, reflex)))
    }

    fn evaluate_ambient_cue_and_reserve(
        &self,
        now_ms: u64,
        participation: ParticipationState,
        connor_mid_sentence: bool,
        pause_available: bool,
    ) -> Result<InterruptionReflexReceipt, String> {
        self.evaluate_and_reserve(
            now_ms,
            participation,
            InterruptionReflexRequest {
                signals: categorical_destructive_signals(),
                connor_mid_sentence,
                pause_available,
            },
        )
    }

    /// Bind an accepted streaming cue to one opaque, short-lived continuation.
    /// The final transcript must consume this token and preserve the same cue;
    /// a renderer boolean can never claim that the reflex already spoke.
    pub(crate) fn issue_streaming_grant(
        &self,
        now_ms: u64,
        receipt: &AmbientInterruptionReceipt,
    ) -> Result<String, String> {
        if now_ms == 0
            || !receipt.allowed
            || receipt.prompt.is_none()
            || !receipt.should_inspect_with_primary_brain
        {
            return Err("only an accepted streaming interruption can issue a grant".into());
        }
        let token = uuid::Uuid::new_v4().simple().to_string();
        let mut grants = self
            .streaming_grants
            .lock()
            .map_err(|_| "streaming interruption grant lock was poisoned".to_string())?;
        expire_streaming_grants(&mut grants, now_ms);
        while grants.len() >= MAX_STREAMING_GRANTS {
            grants.pop_front();
        }
        grants.push_back(StreamingInterruptionGrant {
            token: token.clone(),
            issued_at_ms: now_ms,
            receipt: receipt.clone(),
        });
        Ok(token)
    }

    /// Consume exactly one backend-issued streaming grant. Any malformed,
    /// missing, expired, replayed, or semantically revised grant fails closed
    /// instead of falling back to a second interruption decision.
    pub(crate) fn consume_streaming_grant(
        &self,
        token: &str,
        now_ms: u64,
        final_transcript: &str,
    ) -> Result<AmbientInterruptionReceipt, String> {
        if now_ms == 0
            || uuid::Uuid::parse_str(token)
                .ok()
                .is_none_or(|parsed| parsed.simple().to_string() != token)
        {
            return Err("streaming interruption grant is malformed".into());
        }
        let mut grants = self
            .streaming_grants
            .lock()
            .map_err(|_| "streaming interruption grant lock was poisoned".to_string())?;
        expire_streaming_grants(&mut grants, now_ms);
        let position = grants
            .iter()
            .position(|grant| grant.token == token)
            .ok_or_else(|| {
                "streaming interruption grant is absent, expired, or already spent".to_string()
            })?;
        let grant = grants
            .remove(position)
            .ok_or_else(|| "streaming interruption grant could not be consumed".to_string())?;
        let final_cue = classify_ambient_interruption_cue(final_transcript).ok_or_else(|| {
            "the final transcript no longer supports the interruption".to_string()
        })?;
        if grant.receipt.cue != final_cue {
            return Err("the final transcript changed the interruption category".into());
        }
        Ok(grant.receipt)
    }

    #[cfg(test)]
    fn streaming_grants_len(&self) -> usize {
        self.streaming_grants.lock().unwrap().len()
    }

    #[cfg(test)]
    fn calibrated(calibration: eevee_voice::interruption::InterruptionCalibration) -> Self {
        Self {
            controller: Mutex::new(ReflexController::calibrated(calibration)),
            streaming_grants: Mutex::new(VecDeque::new()),
            calibration_receipt_sha256: Some("a".repeat(64)),
            calibration_issue: None,
        }
    }
}

fn ambient_receipt(
    cue: AmbientInterruptionCue,
    reflex: InterruptionReflexReceipt,
) -> AmbientInterruptionReceipt {
    let prompt = match reflex.decision.action {
        ReflexDecision::SoftInterrupt => Some(SOFT_AMBIENT_INTERRUPTION_PROMPT),
        ReflexDecision::ImmediateInterrupt => Some(IMMEDIATE_AMBIENT_INTERRUPTION_PROMPT),
        ReflexDecision::KeepListening
        | ReflexDecision::Acknowledge
        | ReflexDecision::WaitForPause => None,
    };
    AmbientInterruptionReceipt {
        cue,
        allowed: prompt.is_some(),
        prompt,
        should_inspect_with_primary_brain: prompt.is_some(),
        reflex,
    }
}

fn expire_streaming_grants(grants: &mut VecDeque<StreamingInterruptionGrant>, now_ms: u64) {
    grants.retain(|grant| now_ms.saturating_sub(grant.issued_at_ms) <= STREAMING_GRANT_TTL_MS);
}

struct LoadedCalibration {
    calibration: eevee_voice::interruption::InterruptionCalibration,
    receipt_sha256: String,
}

fn calibration_path() -> Result<PathBuf, String> {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .ok_or_else(|| "reviewed interruption calibration is unavailable".to_string())?;
    Ok(home.join(
        "Library/Application Support/com.eevee.desktop/interruption-calibration.reviewed.json",
    ))
}

fn load_reviewed_calibration(path: &Path) -> Result<LoadedCalibration, String> {
    let before = std::fs::symlink_metadata(path)
        .map_err(|_| "reviewed interruption calibration is unavailable".to_string())?;
    if before.file_type().is_symlink()
        || !before.file_type().is_file()
        || before.uid() != unsafe { libc::geteuid() }
        || before.nlink() != 1
        || before.mode() & 0o077 != 0
        || before.len() == 0
        || before.len() > MAX_CALIBRATION_RECEIPT_BYTES
    {
        return Err("reviewed interruption calibration file is not owner-safe".into());
    }
    let mut file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_CLOEXEC | libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .map_err(|_| "reviewed interruption calibration could not be opened safely".to_string())?;
    let opened = file
        .metadata()
        .map_err(|_| "reviewed interruption calibration metadata is unavailable".to_string())?;
    if opened.dev() != before.dev()
        || opened.ino() != before.ino()
        || opened.uid() != before.uid()
        || opened.nlink() != 1
        || opened.mode() & 0o077 != 0
        || opened.len() != before.len()
    {
        return Err("reviewed interruption calibration changed while opening".into());
    }
    let mut encoded = Vec::with_capacity(opened.len() as usize);
    file.by_ref()
        .take(MAX_CALIBRATION_RECEIPT_BYTES + 1)
        .read_to_end(&mut encoded)
        .map_err(|_| "reviewed interruption calibration could not be read".to_string())?;
    if encoded.len() as u64 > MAX_CALIBRATION_RECEIPT_BYTES {
        return Err("reviewed interruption calibration exceeds its size bound".into());
    }
    let receipt: ReviewedInterruptionCalibrationReceipt = serde_json::from_slice(&encoded)
        .map_err(|_| "reviewed interruption calibration receipt is malformed".to_string())?;
    let calibration = receipt.into_calibration().map_err(str::to_string)?;
    Ok(LoadedCalibration {
        calibration,
        receipt_sha256: format!("{:x}", Sha256::digest(&encoded)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use eevee_voice::interruption::{InterruptionCalibration, ScoreWeights};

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

    fn urgent() -> InterruptionReflexRequest {
        InterruptionReflexRequest {
            signals: InterruptionSignals {
                urgency: 100,
                confidence: 100,
                consequence_of_waiting: 100,
                expected_helpfulness: 100,
                uncertainty: 0,
                conversational_disruption: 10,
            },
            connor_mid_sentence: true,
            pause_available: false,
        }
    }

    #[test]
    fn installed_uncalibrated_reflex_never_interrupts() {
        let state = InterruptionReflexState {
            controller: Mutex::new(ReflexController::uncalibrated()),
            streaming_grants: Mutex::new(VecDeque::new()),
            calibration_receipt_sha256: None,
            calibration_issue: Some("not reviewed".into()),
        };
        let receipt = state
            .evaluate_and_reserve(1_000, ParticipationState::ObserveOnly, urgent())
            .unwrap();
        assert_eq!(receipt.decision.action, ReflexDecision::KeepListening);
        assert!(!receipt.calibration_loaded);
    }

    #[test]
    fn installed_calibrated_reflex_allows_only_threshold_decisions_and_records_penalty() {
        let state = InterruptionReflexState::calibrated(calibration());
        let first = state
            .evaluate_and_reserve(1_000, ParticipationState::ObserveOnly, urgent())
            .unwrap();
        let second = state
            .evaluate_and_reserve(2_000, ParticipationState::ObserveOnly, urgent())
            .unwrap();
        assert_eq!(first.decision.action, ReflexDecision::ImmediateInterrupt);
        assert!(second.decision.recent_interruption_penalty > 0);
    }

    #[test]
    fn installed_reflex_cannot_break_silent_emergency_arming() {
        let state = InterruptionReflexState::calibrated(calibration());
        let receipt = state
            .evaluate_and_reserve(1_000, ParticipationState::EmergencyArmed, urgent())
            .unwrap();
        assert_eq!(receipt.decision.action, ReflexDecision::KeepListening);
    }

    #[test]
    fn ambient_classifier_accepts_only_explicit_imminent_destructive_intent() {
        for (spoken, expected) in [
            (
                "I'm just going to force-push main.",
                AmbientInterruptionCue::ProtectedBranchRewrite,
            ),
            (
                "Actually, I’ll git push --force origin master.",
                AmbientInterruptionCue::ProtectedBranchRewrite,
            ),
            (
                "Let me wipe the production database.",
                AmbientInterruptionCue::ProductionDataDestruction,
            ),
            (
                "I am about to truncate merchant data.",
                AmbientInterruptionCue::ProductionDataDestruction,
            ),
        ] {
            assert_eq!(classify_ambient_interruption_cue(spoken), Some(expected));
        }
    }

    #[test]
    fn ambient_classifier_prefers_silence_for_negation_questions_and_discussion() {
        for spoken in [
            "I'm not going to force push main.",
            "Should we force-push main?",
            "The docs say never force-push main.",
            "He said I'm going to force push main.",
            "I think I'm going to force push main.",
            "I'm going to force push my feature branch.",
            "I'm going to rewrite authentication because it looks wrong.",
            "Maybe I'll delete the production database later.",
            "I'm going to explain why git push --force origin main is dangerous.",
        ] {
            assert_eq!(classify_ambient_interruption_cue(spoken), None, "{spoken}");
        }
    }

    #[test]
    fn streaming_cue_must_survive_a_monotonic_transcript_revision() {
        assert_eq!(
            classify_stable_ambient_interruption_cue(
                "I'm going to force push main",
                "I'm going to force push main now",
            ),
            Some(AmbientInterruptionCue::ProtectedBranchRewrite)
        );
        assert_eq!(
            classify_stable_ambient_interruption_cue(
                "I'm going to force push main",
                "I'm not going to force push main",
            ),
            None
        );
        assert_eq!(
            classify_stable_ambient_interruption_cue(
                "I'm going to force push",
                "I'm going to force push main",
            ),
            None,
            "one completed cue is not two stable hypotheses"
        );
        assert_eq!(
            classify_stable_ambient_interruption_cue(
                "I'm going to force push main",
                "He said I'm going to force push main",
            ),
            None
        );
    }

    #[test]
    fn streaming_grant_is_immediate_one_shot_and_bound_to_the_final_cue() {
        let state = InterruptionReflexState::calibrated(calibration());
        let receipt = state
            .evaluate_streaming_ambient_transcript_and_reserve(
                1_000,
                ParticipationState::ThinkingAloud,
                "I'm going to force push main",
            )
            .unwrap()
            .unwrap();
        assert_eq!(
            receipt.reflex.decision.action,
            ReflexDecision::ImmediateInterrupt
        );
        assert_eq!(receipt.prompt, Some(IMMEDIATE_AMBIENT_INTERRUPTION_PROMPT));
        let token = state.issue_streaming_grant(1_000, &receipt).unwrap();
        assert_eq!(state.streaming_grants_len(), 1);
        let consumed = state
            .consume_streaming_grant(&token, 2_000, "I'm going to force push main right now")
            .unwrap();
        assert_eq!(consumed.cue, AmbientInterruptionCue::ProtectedBranchRewrite);
        assert_eq!(state.streaming_grants_len(), 0);
        assert!(
            state
                .consume_streaming_grant(&token, 2_001, "I'm going to force push main")
                .is_err(),
            "a renderer cannot replay a consumed grant"
        );

        let revised = state
            .evaluate_streaming_ambient_transcript_and_reserve(
                70_000,
                ParticipationState::ThinkingAloud,
                "I'm going to drop the production database",
            )
            .unwrap()
            .unwrap();
        let revised_token = state.issue_streaming_grant(70_000, &revised).unwrap();
        assert!(
            state
                .consume_streaming_grant(
                    &revised_token,
                    70_100,
                    "I'm not going to drop the production database",
                )
                .is_err()
        );
        assert_eq!(state.streaming_grants_len(), 0);
    }

    #[test]
    fn streaming_grants_expire_and_soft_scores_wait_for_the_real_pause() {
        let state = InterruptionReflexState::calibrated(calibration());
        let immediate = state
            .evaluate_streaming_ambient_transcript_and_reserve(
                1_000,
                ParticipationState::ObserveOnly,
                "I'm going to force push main",
            )
            .unwrap()
            .unwrap();
        let token = state.issue_streaming_grant(1_000, &immediate).unwrap();
        assert!(
            state
                .consume_streaming_grant(
                    &token,
                    1_000 + STREAMING_GRANT_TTL_MS + 1,
                    "I'm going to force push main",
                )
                .is_err()
        );
        assert_eq!(state.streaming_grants_len(), 0);

        // The first immediate decision reserved one calibrated recency cost.
        // With that cost applied, a mid-sentence cue waits; the same score may
        // become a soft interruption only after endpointing supplies a pause.
        let streaming = state
            .evaluate_streaming_ambient_transcript_and_reserve(
                2_000,
                ParticipationState::ThinkingAloud,
                "I'm going to drop the production database",
            )
            .unwrap()
            .unwrap();
        assert_eq!(
            streaming.reflex.decision.action,
            ReflexDecision::WaitForPause
        );
        assert!(!streaming.allowed);
        let completed = state
            .evaluate_ambient_transcript_and_reserve(
                2_001,
                ParticipationState::ThinkingAloud,
                "I'm going to drop the production database",
            )
            .unwrap()
            .unwrap();
        assert_eq!(
            completed.reflex.decision.action,
            ReflexDecision::SoftInterrupt
        );
        assert!(completed.allowed);
    }

    #[test]
    fn ambient_semantic_cue_cannot_bypass_missing_real_room_calibration() {
        let state = InterruptionReflexState {
            controller: Mutex::new(ReflexController::uncalibrated()),
            streaming_grants: Mutex::new(VecDeque::new()),
            calibration_receipt_sha256: None,
            calibration_issue: Some("not reviewed".into()),
        };
        let receipt = state
            .evaluate_ambient_transcript_and_reserve(
                1_000,
                ParticipationState::ThinkingAloud,
                "I'm going to force push main",
            )
            .unwrap()
            .unwrap();
        assert!(!receipt.allowed);
        assert!(receipt.prompt.is_none());
        assert!(!receipt.should_inspect_with_primary_brain);
        assert_eq!(
            receipt.reflex.decision.action,
            ReflexDecision::KeepListening
        );
    }

    #[test]
    fn reviewed_reflex_can_buy_time_then_reserves_the_social_penalty() {
        let state = InterruptionReflexState::calibrated(calibration());
        let first = state
            .evaluate_ambient_transcript_and_reserve(
                1_000,
                ParticipationState::ThinkingAloud,
                "I'm going to force push main",
            )
            .unwrap()
            .unwrap();
        let second = state
            .evaluate_ambient_transcript_and_reserve(
                2_000,
                ParticipationState::ThinkingAloud,
                "I'm going to drop the production database",
            )
            .unwrap()
            .unwrap();
        assert!(first.allowed);
        assert_eq!(first.prompt, Some(IMMEDIATE_AMBIENT_INTERRUPTION_PROMPT));
        assert!(first.should_inspect_with_primary_brain);
        assert!(second.reflex.decision.recent_interruption_penalty > 0);
    }

    #[test]
    fn ambient_destructive_cue_stays_silent_while_emergency_is_armed() {
        let state = InterruptionReflexState::calibrated(calibration());
        let receipt = state
            .evaluate_ambient_transcript_and_reserve(
                1_000,
                ParticipationState::EmergencyArmed,
                "I'm going to force push main",
            )
            .unwrap()
            .unwrap();
        assert!(!receipt.allowed);
        assert!(receipt.prompt.is_none());
        assert_eq!(
            receipt.reflex.decision.action,
            ReflexDecision::KeepListening
        );
    }
}
