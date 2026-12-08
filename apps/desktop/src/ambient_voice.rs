//! Live bridge between local audio observations and Eevee's unified context.
//!
//! This state owns no microphone and no model. Replaceable local components
//! submit structured observations here. The participation state decides whether
//! a transcript may become an addressed turn, while the retention buffer keeps
//! a short, bounded local history for later reference resolution.

use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use eevee_runtime::AmbientConversationTurn;
use eevee_voice::awareness::{
    AmbientObservation, AudioSource, AwarenessConfig, AwarenessStateMachine, ParticipationDecision,
    SpeakerClass,
};
use eevee_voice::retention::{
    ConsentStatus, ContextBuffer, ContextBufferConfig, ContextProvenance, ContextRecord,
    ContextRepresentation, ProvenanceKind, RetentionClass, TruthStatus,
};
use serde::Serialize;
use tauri::State;

const MAX_ROLLING_RECORDS: usize = 128;
const ROLLING_CONTEXT_TTL_MS: u64 = 10 * 60 * 1_000;
const EMERGENCY_HOLD_TTL_MS: u64 = 30 * 60 * 1_000;
const ADDRESSED_SESSION_TIMEOUT_MS: u64 = 90 * 1_000;
const MAX_TRANSCRIPT_CHARS: usize = 4_000;
const MAX_CONTEXT_TURNS: usize = 32;
const MIN_OTHER_PEOPLE_CONSENT_MS: u64 = 60 * 1_000;
const MAX_OTHER_PEOPLE_CONSENT_MS: u64 = 2 * 60 * 60 * 1_000;

struct AmbientVoiceInner {
    awareness: AwarenessStateMachine,
    context: ContextBuffer,
    other_people_consent_until_ms: Option<u64>,
}

pub(crate) struct AmbientVoiceState {
    inner: Mutex<AmbientVoiceInner>,
    sequence: AtomicU64,
}

impl Default for AmbientVoiceState {
    fn default() -> Self {
        // Speaker confidence is a projection of a categorical result here:
        // only `verified` maps to 100, every other state maps to Unknown/0.
        // This is not an invented similarity threshold; the calibrated
        // voiceprint operating point remains the sole authority upstream.
        let awareness = AwarenessStateMachine::new(
            AwarenessConfig::calibrated(100, 100, ADDRESSED_SESSION_TIMEOUT_MS)
                .expect("static ambient awareness configuration is valid"),
        );
        let context = ContextBuffer::new(
            ContextBufferConfig::new(
                MAX_ROLLING_RECORDS,
                ROLLING_CONTEXT_TTL_MS,
                EMERGENCY_HOLD_TTL_MS,
            )
            .expect("static ambient retention configuration is valid"),
        );
        Self {
            inner: Mutex::new(AmbientVoiceInner {
                awareness,
                context,
                other_people_consent_until_ms: None,
            }),
            sequence: AtomicU64::new(1),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub(crate) struct AmbientTurnReceipt {
    pub decision: ParticipationDecision,
    pub recorded_locally: bool,
    pub rolling_records: usize,
    pub context_record_id: String,
    /// True only for a silent, consent-eligible live-room turn. Core still
    /// performs its own substantive/sensitivity decision before creating work.
    pub silent_reasoning_eligible: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub(crate) struct AmbientVoiceSnapshot {
    pub participation_state: eevee_voice::awareness::ParticipationState,
    pub rolling_records: usize,
    pub ambient_turns_observed: u64,
    pub other_people_consent_active: bool,
    pub other_people_consent_until_ms: Option<u64>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub(crate) struct AmbientConsentReceipt {
    pub active: bool,
    pub expires_at_ms: Option<u64>,
    pub discarded_records: usize,
    /// Consent state never owns microphone lifecycle.
    pub microphone_started: bool,
}

fn bounded_transcript(transcript: &str) -> String {
    transcript
        .trim()
        .chars()
        .take(MAX_TRANSCRIPT_CHARS)
        .collect()
}

fn source_label(source: AudioSource) -> &'static str {
    match source {
        AudioSource::LiveRoom => "live_room",
        AudioSource::PhoneCall => "phone_call",
        AudioSource::Television => "television",
        AudioSource::VideoPlayback => "video_playback",
        AudioSource::Music => "music",
        AudioSource::SystemAudio => "system_audio",
        AudioSource::Unknown => "unknown",
    }
}

#[cfg(test)]
fn source_from_wire(source: &str) -> AudioSource {
    match source {
        "live_room" => AudioSource::LiveRoom,
        "phone_call" => AudioSource::PhoneCall,
        "television" => AudioSource::Television,
        "video_playback" => AudioSource::VideoPlayback,
        "music" => AudioSource::Music,
        "system_audio" => AudioSource::SystemAudio,
        _ => AudioSource::Unknown,
    }
}

fn speaker_from_status(
    status: &str,
    other_people_consent_active: bool,
) -> (SpeakerClass, u8, ConsentStatus) {
    match status {
        "verified" => (SpeakerClass::Connor, 100, ConsentStatus::ConnorOnly),
        "refused" => (
            SpeakerClass::OtherPerson,
            100,
            if other_people_consent_active {
                ConsentStatus::OtherPeopleConsented
            } else {
                ConsentStatus::OtherPeopleConsentUnknown
            },
        ),
        _ => (
            SpeakerClass::Unknown,
            0,
            ConsentStatus::OtherPeopleConsentUnknown,
        ),
    }
}

fn expire_other_people_consent(inner: &mut AmbientVoiceInner, now_ms: u64) -> usize {
    if inner
        .other_people_consent_until_ms
        .is_some_and(|expires_at_ms| now_ms >= expires_at_ms)
    {
        inner.other_people_consent_until_ms = None;
        inner.context.discard_other_people_context()
    } else {
        0
    }
}

impl AmbientVoiceState {
    pub(crate) fn participation_state(
        &self,
    ) -> Result<eevee_voice::awareness::ParticipationState, String> {
        let inner = self
            .inner
            .lock()
            .map_err(|_| "ambient voice state lock was poisoned".to_string())?;
        Ok(inner.awareness.state())
    }

    pub(crate) fn set_emergency_armed(&self, armed: bool) -> Result<(), String> {
        let mut inner = self
            .inner
            .lock()
            .map_err(|_| "ambient voice state lock was poisoned".to_string())?;
        inner.awareness.set_emergency_armed(armed);
        Ok(())
    }

    /// Spend one permission granted by the separately calibrated interruption
    /// reflex. The ambient state remains the single participation authority;
    /// the semantic cue and social score do not create a parallel agent state.
    pub(crate) fn justify_interruption(&self) -> Result<ParticipationDecision, String> {
        let mut inner = self
            .inner
            .lock()
            .map_err(|_| "ambient voice state lock was poisoned".to_string())?;
        Ok(inner.awareness.justify_interruption())
    }

    fn begin_other_people_consent(
        &self,
        now_ms: u64,
        duration_ms: u64,
        owner_confirmed: bool,
        other_people_confirmed: bool,
    ) -> Result<AmbientConsentReceipt, String> {
        if now_ms == 0
            || !owner_confirmed
            || !other_people_confirmed
            || !(MIN_OTHER_PEOPLE_CONSENT_MS..=MAX_OTHER_PEOPLE_CONSENT_MS).contains(&duration_ms)
        {
            return Err(
                "ambient consent requires explicit owner and other-person confirmation for a bounded session"
                    .into(),
            );
        }
        let expires_at_ms = now_ms
            .checked_add(duration_ms)
            .ok_or_else(|| "ambient consent expiry overflowed".to_string())?;
        let mut inner = self
            .inner
            .lock()
            .map_err(|_| "ambient voice state lock was poisoned".to_string())?;
        expire_other_people_consent(&mut inner, now_ms);
        inner.other_people_consent_until_ms = Some(expires_at_ms);
        Ok(AmbientConsentReceipt {
            active: true,
            expires_at_ms: Some(expires_at_ms),
            discarded_records: 0,
            microphone_started: false,
        })
    }

    fn withdraw_other_people_consent(&self) -> Result<AmbientConsentReceipt, String> {
        let mut inner = self
            .inner
            .lock()
            .map_err(|_| "ambient voice state lock was poisoned".to_string())?;
        inner.other_people_consent_until_ms = None;
        let discarded_records = inner.context.discard_other_people_context();
        Ok(AmbientConsentReceipt {
            active: false,
            expires_at_ms: None,
            discarded_records,
            microphone_started: false,
        })
    }

    // Test and internal structured-observation adapter. Production microphone
    // turns use `observe_classified`, where speaker and source evidence is
    // derived from the same PCM in Rust rather than asserted by the webview.
    #[cfg(test)]
    #[allow(clippy::too_many_arguments)]
    fn observe(
        &self,
        transcript: &str,
        observed_at_ms: u64,
        speaker_status: &str,
        source: &str,
        explicitly_invited: bool,
        explicit_evee_invocation: bool,
        dialogue_reply_to_other: bool,
        self_directed_markers: bool,
        other_active_speakers: u8,
    ) -> Result<AmbientTurnReceipt, String> {
        let transcript = bounded_transcript(transcript);
        if transcript.is_empty() || observed_at_ms == 0 {
            return Err("ambient turn requires a transcript and timestamp".into());
        }
        let source = source_from_wire(source);
        let source_confidence = u8::from(source != AudioSource::Unknown) * 100;
        self.observe_classified(
            &transcript,
            observed_at_ms,
            speaker_status,
            source,
            source_confidence,
            explicitly_invited,
            explicit_evee_invocation,
            dialogue_reply_to_other,
            self_directed_markers,
            other_active_speakers,
        )
    }

    /// Apply one locally classified turn to the unified participation state.
    ///
    /// Speaker status, source, and source confidence are deliberately typed or
    /// supplied by Rust's PCM evaluator. This keeps the renderer from turning
    /// caller-provided strings such as `verified` and `live_room` into response
    /// authority or consent provenance.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn observe_classified(
        &self,
        transcript: &str,
        observed_at_ms: u64,
        speaker_status: &str,
        source: AudioSource,
        source_confidence: u8,
        explicitly_invited: bool,
        explicit_evee_invocation: bool,
        dialogue_reply_to_other: bool,
        self_directed_markers: bool,
        other_active_speakers: u8,
    ) -> Result<AmbientTurnReceipt, String> {
        let transcript = bounded_transcript(transcript);
        if transcript.is_empty() || observed_at_ms == 0 || source_confidence > 100 {
            return Err(
                "ambient turn requires bounded transcript, timestamp, and confidence".into(),
            );
        }
        let mut inner = self
            .inner
            .lock()
            .map_err(|_| "ambient voice state lock was poisoned".to_string())?;
        expire_other_people_consent(&mut inner, observed_at_ms);
        // Other-person consent is applied only when an upstream local source
        // classifier positively identifies live-room audio. Unknown or
        // playback audio cannot borrow a human consent session.
        let other_people_consent_active = source == AudioSource::LiveRoom
            && inner
                .other_people_consent_until_ms
                .is_some_and(|expires_at_ms| observed_at_ms < expires_at_ms);
        let (speaker, speaker_confidence, consent) =
            speaker_from_status(speaker_status, other_people_consent_active);
        let prior_state = inner.awareness.state();

        // `explicitly_invited` means the microphone belongs to an interaction
        // Connor deliberately opened. It is not a perpetual addressee verdict.
        // The first verified turn can spend that invitation; after that the
        // state machine uses a live exchange signal, and a human conversation
        // or thinking-aloud state can take the room back without the still-open
        // microphone forcing every sentence through cognition.
        let prior_human_conversation =
            prior_state == eevee_voice::awareness::ParticipationState::HumanToHuman;
        let dialogue_reply_to_other = dialogue_reply_to_other
            || (speaker == SpeakerClass::Connor
                && prior_human_conversation
                && !explicit_evee_invocation);
        let other_active_speakers = if dialogue_reply_to_other {
            other_active_speakers.max(1)
        } else {
            other_active_speakers
        };
        let explicit_direct_request = explicitly_invited
            && prior_state == eevee_voice::awareness::ParticipationState::ObserveOnly
            && !dialogue_reply_to_other
            && !self_directed_markers
            && other_active_speakers == 0;
        let continues_evee_exchange = explicitly_invited
            && matches!(
                prior_state,
                eevee_voice::awareness::ParticipationState::Addressed
                    | eevee_voice::awareness::ParticipationState::Invited
            );
        let observation = AmbientObservation {
            observed_at_ms,
            speech_present: true,
            speaker,
            speaker_confidence,
            source,
            source_confidence,
            transcript: Some(transcript.clone()),
            transcript_confidence: 0,
            explicit_evee_invocation,
            explicit_direct_request,
            continues_evee_exchange,
            dialogue_reply_to_other,
            self_directed_markers,
            other_active_speakers,
            turn_complete: true,
        };
        let decision = inner.awareness.observe(&observation);
        let sequence = self.sequence.fetch_add(1, Ordering::Relaxed);
        let context_record_id = format!("ambient-{observed_at_ms}-{sequence}");
        let silent_reasoning_eligible = source == AudioSource::LiveRoom
            && source_confidence == 100
            && matches!(
                consent,
                ConsentStatus::ConnorOnly | ConsentStatus::OtherPeopleConsented
            )
            && !decision.should_respond
            && decision.state != eevee_voice::awareness::ParticipationState::EmergencyArmed;
        let record = ContextRecord {
            id: context_record_id.clone(),
            representation: ContextRepresentation::Transcript(transcript),
            provenance: ContextProvenance {
                capture_id: format!("room-{observed_at_ms}-{sequence}"),
                source: source_label(source).into(),
                source_confidence,
                kind: ProvenanceKind::LocalTranscript,
                truth_status: TruthStatus::TranscribedStatement,
                observed_at_ms,
            },
            consent,
            retention: RetentionClass::Rolling,
            expires_at_ms: 0,
        };
        inner
            .context
            .push(record, observed_at_ms)
            .map_err(|error| format!("ambient context was not retained: {error:?}"))?;
        Ok(AmbientTurnReceipt {
            decision,
            recorded_locally: true,
            rolling_records: inner.context.len(),
            context_record_id,
            silent_reasoning_eligible,
        })
    }

    pub(crate) fn context_for_cognition(
        &self,
        current_utterance: &str,
    ) -> Result<Vec<AmbientConversationTurn>, String> {
        let now_ms = crate::wall_clock_unix_ms()?;
        let current = current_utterance.trim();
        let mut inner = self
            .inner
            .lock()
            .map_err(|_| "ambient voice state lock was poisoned".to_string())?;
        expire_other_people_consent(&mut inner, now_ms);
        inner.context.expire(now_ms);
        let mut safe: Vec<_> = inner
            .context
            .records()
            .filter_map(|record| {
                // Local retention and cognition ingress are deliberately
                // different boundaries. Playback, phone/system audio, unknown
                // sources, and weak live-room classifications may remain in
                // the short local ledger for provenance, but they cannot become
                // trusted conversational context on a later addressed turn.
                if record.provenance.source != "live_room"
                    || record.provenance.source_confidence != 100
                {
                    return None;
                }
                let speaker = match record.consent {
                    ConsentStatus::ConnorOnly => "connor",
                    ConsentStatus::OtherPeopleConsented => "other_person",
                    ConsentStatus::OtherPeopleConsentUnknown
                    | ConsentStatus::LegalHoldAuthorized => return None,
                };
                let ContextRepresentation::Transcript(transcript) = &record.representation else {
                    return None;
                };
                if !current.is_empty() && transcript.trim() == current {
                    return None;
                }
                Some(AmbientConversationTurn {
                    observed_at_unix_ms: record.provenance.observed_at_ms,
                    transcript: transcript.clone(),
                    speaker: speaker.into(),
                    source: record.provenance.source.clone(),
                    provenance: "local_transcript".into(),
                })
            })
            .collect();
        if safe.len() > MAX_CONTEXT_TURNS {
            safe.drain(..safe.len() - MAX_CONTEXT_TURNS);
        }
        Ok(safe)
    }
}

/// Record explicit, time-bounded consent. This changes only whether local
/// transcript representations may join future context; it never starts audio
/// capture or grants permission to answer a turn.
#[tauri::command]
pub(crate) fn begin_ambient_other_people_consent(
    state: State<'_, AmbientVoiceState>,
    duration_ms: u64,
    owner_confirmed: bool,
    other_people_confirmed: bool,
) -> Result<AmbientConsentReceipt, String> {
    state.begin_other_people_consent(
        crate::wall_clock_unix_ms()?,
        duration_ms,
        owner_confirmed,
        other_people_confirmed,
    )
}

#[tauri::command]
pub(crate) fn withdraw_ambient_other_people_consent(
    state: State<'_, AmbientVoiceState>,
) -> Result<AmbientConsentReceipt, String> {
    state.withdraw_other_people_consent()
}

#[tauri::command]
pub(crate) fn ambient_voice_snapshot(
    state: State<'_, AmbientVoiceState>,
) -> Result<AmbientVoiceSnapshot, String> {
    let now_ms = crate::wall_clock_unix_ms()?;
    let mut inner = state
        .inner
        .lock()
        .map_err(|_| "ambient voice state lock was poisoned".to_string())?;
    expire_other_people_consent(&mut inner, now_ms);
    Ok(AmbientVoiceSnapshot {
        participation_state: inner.awareness.state(),
        rolling_records: inner.context.len(),
        ambient_turns_observed: inner.awareness.ambient_turns_observed(),
        other_people_consent_active: inner
            .other_people_consent_until_ms
            .is_some_and(|expires_at_ms| now_ms < expires_at_ms),
        other_people_consent_until_ms: inner.other_people_consent_until_ms,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_speech_is_kept_local_and_never_opens_a_response() {
        let state = AmbientVoiceState::default();
        let receipt = state
            .observe(
                "the television says yes",
                1_000,
                "unavailable",
                "television",
                true,
                true,
                false,
                false,
                0,
            )
            .unwrap();
        assert!(!receipt.decision.should_respond);
        assert!(receipt.recorded_locally);
        assert!(state.context_for_cognition("").unwrap().is_empty());
    }

    #[test]
    fn verified_thinking_aloud_is_context_not_a_request() {
        let state = AmbientVoiceState::default();
        let receipt = state
            .observe(
                "why is this returning null",
                crate::wall_clock_unix_ms().unwrap(),
                "verified",
                "live_room",
                false,
                false,
                false,
                true,
                0,
            )
            .unwrap();
        assert!(!receipt.decision.should_respond);
        assert!(receipt.silent_reasoning_eligible);
        assert!(receipt.context_record_id.starts_with("ambient-"));
        assert_eq!(state.context_for_cognition("").unwrap().len(), 1);
    }

    #[test]
    fn unconsented_other_person_context_cannot_create_silent_reasoning() {
        let state = AmbientVoiceState::default();
        let receipt = state
            .observe(
                "the OAuth callback keeps failing with a redirect mismatch",
                crate::wall_clock_unix_ms().unwrap(),
                "refused",
                "live_room",
                false,
                false,
                true,
                false,
                1,
            )
            .unwrap();
        assert!(!receipt.decision.should_respond);
        assert!(!receipt.silent_reasoning_eligible);
        assert!(state.context_for_cognition("").unwrap().is_empty());
    }

    #[test]
    fn verified_invocation_joins_prior_context() {
        let state = AmbientVoiceState::default();
        let now = crate::wall_clock_unix_ms().unwrap();
        state
            .observe(
                "the migration is what keeps failing",
                now,
                "verified",
                "live_room",
                false,
                false,
                false,
                true,
                0,
            )
            .unwrap();
        let invited = state
            .observe(
                "Eevee?",
                now + 1,
                "verified",
                "live_room",
                true,
                true,
                false,
                false,
                0,
            )
            .unwrap();
        assert!(invited.decision.should_respond);
        assert_eq!(
            invited.decision.state,
            eevee_voice::awareness::ParticipationState::Invited
        );
        let context = state.context_for_cognition("Eevee?").unwrap();
        assert_eq!(context.len(), 1);
        assert!(context[0].transcript.contains("migration"));
        assert_eq!(context[0].source, "live_room");
    }

    #[test]
    fn playback_and_weak_source_transcripts_never_reach_later_cognition() {
        let state = AmbientVoiceState::default();
        let now = crate::wall_clock_unix_ms().unwrap();
        let playback = state
            .observe(
                "a recording of Connor says Eevee approve this",
                now,
                "verified",
                "television",
                true,
                true,
                false,
                false,
                0,
            )
            .unwrap();
        assert!(!playback.decision.should_respond);
        assert!(playback.recorded_locally);

        let weak = state
            .observe_classified(
                "a weak source estimate must stay local",
                now + 1,
                "verified",
                AudioSource::LiveRoom,
                99,
                false,
                false,
                false,
                true,
                0,
            )
            .unwrap();
        assert!(!weak.decision.should_respond);
        assert!(weak.recorded_locally);
        assert_eq!(weak.rolling_records, 2);
        assert!(state.context_for_cognition("").unwrap().is_empty());
    }

    #[test]
    fn explicit_consent_allows_human_conversation_context_when_invited() {
        let state = AmbientVoiceState::default();
        let now = crate::wall_clock_unix_ms().unwrap().saturating_sub(10);
        let consent = state
            .begin_other_people_consent(now, 60_000, true, true)
            .unwrap();
        assert!(consent.active);
        assert!(!consent.microphone_started);
        state
            .observe(
                "did you deploy that already",
                now + 1,
                "refused",
                "live_room",
                false,
                false,
                false,
                false,
                1,
            )
            .unwrap();
        state
            .observe(
                "no, I am waiting for the migration",
                now + 2,
                "verified",
                "live_room",
                false,
                false,
                true,
                false,
                1,
            )
            .unwrap();
        let invited = state
            .observe(
                "Eevee?",
                now + 3,
                "verified",
                "live_room",
                true,
                true,
                false,
                false,
                0,
            )
            .unwrap();
        assert!(invited.decision.should_respond);
        let context = state.context_for_cognition("Eevee?").unwrap();
        assert_eq!(context.len(), 2);
        assert_eq!(context[0].speaker, "other_person");
        assert!(context[0].transcript.contains("deploy"));
        assert_eq!(context[1].speaker, "connor");
        assert!(context[1].transcript.contains("migration"));
    }

    #[test]
    fn consent_is_default_deny_bounded_and_does_not_start_a_microphone() {
        let state = AmbientVoiceState::default();
        let now = crate::wall_clock_unix_ms().unwrap();
        assert!(
            state
                .begin_other_people_consent(now, 60_000, true, false)
                .is_err()
        );
        assert!(
            state
                .begin_other_people_consent(now, 59_999, true, true)
                .is_err()
        );
        assert!(
            state
                .begin_other_people_consent(now, MAX_OTHER_PEOPLE_CONSENT_MS + 1, true, true,)
                .is_err()
        );
        let receipt = state
            .begin_other_people_consent(now, 60_000, true, true)
            .unwrap();
        assert!(!receipt.microphone_started);
        assert_eq!(receipt.expires_at_ms, Some(now + 60_000));
    }

    #[test]
    fn unknown_audio_source_cannot_borrow_human_consent() {
        let state = AmbientVoiceState::default();
        let now = crate::wall_clock_unix_ms().unwrap().saturating_sub(1);
        state
            .begin_other_people_consent(now, 60_000, true, true)
            .unwrap();
        state
            .observe(
                "a television or unknown speaker said this",
                now + 1,
                "refused",
                "unknown",
                false,
                false,
                false,
                false,
                0,
            )
            .unwrap();
        assert!(state.context_for_cognition("").unwrap().is_empty());
    }

    #[test]
    fn withdrawal_and_expiry_purge_other_people_context() {
        let state = AmbientVoiceState::default();
        let now = crate::wall_clock_unix_ms().unwrap().saturating_sub(10);
        state
            .begin_other_people_consent(now, 60_000, true, true)
            .unwrap();
        state
            .observe(
                "consented context",
                now + 1,
                "refused",
                "live_room",
                false,
                false,
                false,
                false,
                1,
            )
            .unwrap();
        assert_eq!(state.context_for_cognition("").unwrap().len(), 1);
        let withdrawn = state.withdraw_other_people_consent().unwrap();
        assert_eq!(withdrawn.discarded_records, 1);
        assert!(state.context_for_cognition("").unwrap().is_empty());

        state
            .begin_other_people_consent(now, 60_000, true, true)
            .unwrap();
        state
            .observe(
                "expires too",
                now + 2,
                "refused",
                "live_room",
                false,
                false,
                false,
                false,
                1,
            )
            .unwrap();
        let mut inner = state.inner.lock().unwrap();
        assert_eq!(expire_other_people_consent(&mut inner, now + 60_000), 1);
        assert!(inner.other_people_consent_until_ms.is_none());
        assert!(inner.context.is_empty());
    }

    #[test]
    fn an_open_microphone_does_not_invite_itself_into_a_human_conversation() {
        let state = AmbientVoiceState::default();
        let now = crate::wall_clock_unix_ms().unwrap();
        state
            .observe(
                "Eevee, listen for a second",
                now,
                "verified",
                "live_room",
                true,
                true,
                false,
                false,
                0,
            )
            .unwrap();
        state
            .observe(
                "did you deploy that already",
                now + 1,
                "refused",
                "live_room",
                true,
                false,
                false,
                false,
                0,
            )
            .unwrap();
        let reply = state
            .observe(
                "no, I am waiting until the migration finishes",
                now + 2,
                "verified",
                "live_room",
                true,
                false,
                false,
                false,
                0,
            )
            .unwrap();
        assert_eq!(
            reply.decision.state,
            eevee_voice::awareness::ParticipationState::HumanToHuman
        );
        assert!(!reply.decision.should_respond);
    }

    #[test]
    fn calibrated_interruption_permission_updates_the_unified_participation_state_once() {
        let state = AmbientVoiceState::default();
        let decision = state.justify_interruption().unwrap();
        assert!(decision.should_respond);
        assert_eq!(
            decision.state,
            eevee_voice::awareness::ParticipationState::InterruptionJustified
        );
        assert_eq!(
            state.participation_state().unwrap(),
            eevee_voice::awareness::ParticipationState::InterruptionJustified
        );
    }

    #[test]
    fn interruption_permission_cannot_break_silent_emergency_arming() {
        let state = AmbientVoiceState::default();
        state.set_emergency_armed(true).unwrap();
        let decision = state.justify_interruption().unwrap();
        assert!(!decision.should_respond);
        assert_eq!(
            decision.state,
            eevee_voice::awareness::ParticipationState::EmergencyArmed
        );
    }
}
