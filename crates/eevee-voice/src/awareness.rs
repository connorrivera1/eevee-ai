//! Conservative addressee detection and conversational participation state.
//!
//! This module consumes structured observations from replaceable local audio
//! components. It does not open a microphone and it does not generate a reply.
//! Its only authority is deciding whether a recognized turn may reach Eevee's
//! cognition as an addressed turn. Ambiguity always resolves to silence.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SpeakerClass {
    NoSpeaker,
    Connor,
    OtherPerson,
    MultiplePeople,
    Unknown,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AudioSource {
    LiveRoom,
    PhoneCall,
    Television,
    VideoPlayback,
    Music,
    SystemAudio,
    Unknown,
}

impl AudioSource {
    pub const fn is_playback(self) -> bool {
        matches!(
            self,
            Self::Television | Self::VideoPlayback | Self::Music | Self::SystemAudio
        )
    }
}

/// The minimum set of distinctions the ambient listener must preserve.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum AddresseeClass {
    NoSpeech,
    NonConnorSpeech,
    ConnorToOtherPerson,
    ConnorThinkingAloud,
    ConnorToEevee,
    MultipartyConversation,
    Uncertain,
}

/// Eevee's current relationship to the room, not a second personality.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ParticipationState {
    ObserveOnly,
    ThinkingAloud,
    HumanToHuman,
    Addressed,
    Invited,
    InterruptionJustified,
    EmergencyArmed,
}

impl ParticipationState {
    pub const fn permits_response(self) -> bool {
        matches!(
            self,
            Self::Addressed | Self::Invited | Self::InterruptionJustified
        )
    }
}

/// Signals produced by local components and current computer/task context.
/// Confidence values are integer percentages so decisions are deterministic.
#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub struct AmbientObservation {
    pub observed_at_ms: u64,
    pub speech_present: bool,
    pub speaker: SpeakerClass,
    pub speaker_confidence: u8,
    pub source: AudioSource,
    pub source_confidence: u8,
    pub transcript: Option<String>,
    pub transcript_confidence: u8,
    pub explicit_evee_invocation: bool,
    pub explicit_direct_request: bool,
    pub continues_evee_exchange: bool,
    pub dialogue_reply_to_other: bool,
    pub self_directed_markers: bool,
    pub other_active_speakers: u8,
    pub turn_complete: bool,
}

impl AmbientObservation {
    pub fn silence(observed_at_ms: u64) -> Self {
        Self {
            observed_at_ms,
            speech_present: false,
            speaker: SpeakerClass::NoSpeaker,
            speaker_confidence: 100,
            source: AudioSource::LiveRoom,
            source_confidence: 100,
            transcript: None,
            transcript_confidence: 0,
            explicit_evee_invocation: false,
            explicit_direct_request: false,
            continues_evee_exchange: false,
            dialogue_reply_to_other: false,
            self_directed_markers: false,
            other_active_speakers: 0,
            turn_complete: false,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub struct AwarenessConfig {
    /// Derived from EEVEE-VOICE-BENCH, never from microphone loudness.
    pub minimum_connor_speaker_confidence: u8,
    /// Source classification must clear this before playback can be trusted.
    pub minimum_source_confidence: u8,
    /// An addressed exchange expires without a continuing signal.
    pub addressed_session_timeout_ms: u64,
}

impl AwarenessConfig {
    pub const fn calibrated(
        minimum_connor_speaker_confidence: u8,
        minimum_source_confidence: u8,
        addressed_session_timeout_ms: u64,
    ) -> Option<Self> {
        if minimum_connor_speaker_confidence > 100
            || minimum_source_confidence > 100
            || addressed_session_timeout_ms == 0
        {
            return None;
        }
        Some(Self {
            minimum_connor_speaker_confidence,
            minimum_source_confidence,
            addressed_session_timeout_ms,
        })
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub struct ParticipationDecision {
    pub addressee: AddresseeClass,
    pub state: ParticipationState,
    pub should_respond: bool,
    pub preserve_as_ambient_context: bool,
    pub reason: String,
}

#[derive(Clone, Debug)]
pub struct AwarenessStateMachine {
    config: AwarenessConfig,
    state: ParticipationState,
    last_addressed_at_ms: Option<u64>,
    ambient_turns_observed: u64,
    emergency_armed: bool,
}

impl AwarenessStateMachine {
    pub fn new(config: AwarenessConfig) -> Self {
        Self {
            config,
            state: ParticipationState::ObserveOnly,
            last_addressed_at_ms: None,
            ambient_turns_observed: 0,
            emergency_armed: false,
        }
    }

    pub const fn state(&self) -> ParticipationState {
        if self.emergency_armed {
            ParticipationState::EmergencyArmed
        } else {
            self.state
        }
    }

    pub const fn ambient_turns_observed(&self) -> u64 {
        self.ambient_turns_observed
    }

    /// Emergency arming is an overlay. It never grants permission to speak.
    pub fn set_emergency_armed(&mut self, armed: bool) {
        let was_armed = self.emergency_armed;
        self.emergency_armed = armed;
        // The installed emergency gate reports `false` for every ordinary
        // voice turn before the addressee observation is applied. A false to
        // false report is therefore a no-op; resetting there erases a live
        // addressed exchange between every pair of turns. A real armed to
        // disarmed transition is different: the emergency challenge consumed
        // its turns outside normal cognition, so an old addressed session must
        // not reappear and authorize an unrelated later sentence.
        if was_armed && !armed {
            self.state = ParticipationState::ObserveOnly;
            self.last_addressed_at_ms = None;
        }
    }

    /// A separately justified interruption may open the response gate once.
    pub fn justify_interruption(&mut self) -> ParticipationDecision {
        if self.emergency_armed {
            return ParticipationDecision {
                addressee: AddresseeClass::Uncertain,
                state: ParticipationState::EmergencyArmed,
                should_respond: false,
                preserve_as_ambient_context: true,
                reason: "emergency arming is silent".into(),
            };
        }
        self.state = ParticipationState::InterruptionJustified;
        ParticipationDecision {
            addressee: AddresseeClass::Uncertain,
            state: self.state,
            should_respond: true,
            preserve_as_ambient_context: true,
            reason: "the calibrated reflex layer justified one interruption".into(),
        }
    }

    pub fn observe(&mut self, observation: &AmbientObservation) -> ParticipationDecision {
        let class = self.classify(observation);
        let had_prior_ambient_context = self.ambient_turns_observed > 0;

        if observation.speech_present && observation.turn_complete {
            self.ambient_turns_observed = self.ambient_turns_observed.saturating_add(1);
        }

        if self.emergency_armed {
            return ParticipationDecision {
                addressee: class,
                state: ParticipationState::EmergencyArmed,
                should_respond: false,
                preserve_as_ambient_context: observation.speech_present,
                reason: "emergency arming remains silent until its authorization protocol runs"
                    .into(),
            };
        }

        let prior = self.state;
        let (state, reason) = match class {
            AddresseeClass::NoSpeech => {
                if self.addressed_session_is_live(observation.observed_at_ms) {
                    (prior, "silence does not end a live addressed exchange")
                } else {
                    (ParticipationState::ObserveOnly, "no speech")
                }
            }
            AddresseeClass::NonConnorSpeech => {
                if observation.source.is_playback() {
                    (
                        ParticipationState::ObserveOnly,
                        "playback is context, never an addressee",
                    )
                } else {
                    (
                        ParticipationState::HumanToHuman,
                        "another person is speaking",
                    )
                }
            }
            AddresseeClass::ConnorToOtherPerson | AddresseeClass::MultipartyConversation => (
                ParticipationState::HumanToHuman,
                "Connor is participating in a human conversation",
            ),
            AddresseeClass::ConnorThinkingAloud => (
                ParticipationState::ThinkingAloud,
                "Connor appears to be reasoning aloud",
            ),
            AddresseeClass::ConnorToEevee => {
                self.last_addressed_at_ms = Some(observation.observed_at_ms);
                if observation.explicit_evee_invocation
                    && had_prior_ambient_context
                    && !matches!(
                        prior,
                        ParticipationState::Addressed | ParticipationState::Invited
                    )
                {
                    (
                        ParticipationState::Invited,
                        "verified Connor invocation joins the existing ambient context",
                    )
                } else {
                    (
                        ParticipationState::Addressed,
                        "verified Connor addressed Eevee",
                    )
                }
            }
            AddresseeClass::Uncertain => (
                ParticipationState::ObserveOnly,
                "addressee evidence is ambiguous, so silence wins",
            ),
        };
        self.state = state;

        ParticipationDecision {
            addressee: class,
            state,
            should_respond: state.permits_response(),
            preserve_as_ambient_context: observation.speech_present,
            reason: reason.into(),
        }
    }

    pub fn classify(&self, observation: &AmbientObservation) -> AddresseeClass {
        if !observation.speech_present || observation.speaker == SpeakerClass::NoSpeaker {
            return AddresseeClass::NoSpeech;
        }

        if observation.source.is_playback()
            && observation.source_confidence >= self.config.minimum_source_confidence
        {
            return AddresseeClass::NonConnorSpeech;
        }

        match observation.speaker {
            SpeakerClass::NoSpeaker => AddresseeClass::NoSpeech,
            SpeakerClass::OtherPerson => AddresseeClass::NonConnorSpeech,
            SpeakerClass::MultiplePeople => AddresseeClass::MultipartyConversation,
            SpeakerClass::Unknown => AddresseeClass::Uncertain,
            SpeakerClass::Connor => {
                if observation.speaker_confidence < self.config.minimum_connor_speaker_confidence {
                    return AddresseeClass::Uncertain;
                }
                // Her name is the only signal strong enough to override the
                // room's current conversational shape. A generic direct-request
                // or continuation flag is not: people ask each other questions
                // and Connor reasons aloud while an Eevee session is still open.
                if observation.explicit_evee_invocation {
                    return AddresseeClass::ConnorToEevee;
                }
                if observation.dialogue_reply_to_other {
                    return AddresseeClass::ConnorToOtherPerson;
                }
                if observation.other_active_speakers > 0 {
                    return AddresseeClass::MultipartyConversation;
                }
                if observation.self_directed_markers {
                    return AddresseeClass::ConnorThinkingAloud;
                }
                if observation.explicit_direct_request
                    || (observation.continues_evee_exchange
                        && self.addressed_session_is_live(observation.observed_at_ms))
                {
                    return AddresseeClass::ConnorToEevee;
                }
                AddresseeClass::Uncertain
            }
        }
    }

    fn addressed_session_is_live(&self, now_ms: u64) -> bool {
        self.last_addressed_at_ms.is_some_and(|last| {
            now_ms.saturating_sub(last) <= self.config.addressed_session_timeout_ms
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> AwarenessConfig {
        AwarenessConfig::calibrated(85, 80, 30_000).unwrap()
    }

    fn connor(at: u64, transcript: &str) -> AmbientObservation {
        AmbientObservation {
            observed_at_ms: at,
            speech_present: true,
            speaker: SpeakerClass::Connor,
            speaker_confidence: 97,
            source: AudioSource::LiveRoom,
            source_confidence: 99,
            transcript: Some(transcript.into()),
            transcript_confidence: 95,
            explicit_evee_invocation: false,
            explicit_direct_request: false,
            continues_evee_exchange: false,
            dialogue_reply_to_other: false,
            self_directed_markers: false,
            other_active_speakers: 0,
            turn_complete: true,
        }
    }

    #[test]
    fn hearing_connor_is_not_permission_to_answer() {
        let mut machine = AwarenessStateMachine::new(config());
        let decision = machine.observe(&connor(1_000, "why is this returning null"));
        assert_eq!(decision.addressee, AddresseeClass::Uncertain);
        assert_eq!(decision.state, ParticipationState::ObserveOnly);
        assert!(!decision.should_respond);
    }

    #[test]
    fn name_mention_without_direct_address_stays_silent() {
        let mut machine = AwarenessStateMachine::new(config());
        let decision = machine.observe(&connor(1_000, "I told Eevee about Meridian yesterday"));
        assert_eq!(decision.addressee, AddresseeClass::Uncertain);
        assert_eq!(decision.state, ParticipationState::ObserveOnly);
        assert!(!decision.should_respond);
        assert!(decision.preserve_as_ambient_context);
    }

    #[test]
    fn thinking_aloud_is_context_and_silence() {
        let mut machine = AwarenessStateMachine::new(config());
        let mut observation = connor(1_000, "why the hell is this returning null");
        observation.self_directed_markers = true;
        let decision = machine.observe(&observation);
        assert_eq!(decision.addressee, AddresseeClass::ConnorThinkingAloud);
        assert_eq!(decision.state, ParticipationState::ThinkingAloud);
        assert!(!decision.should_respond);
        assert!(decision.preserve_as_ambient_context);
    }

    #[test]
    fn dialogue_reply_is_human_to_human() {
        let mut machine = AwarenessStateMachine::new(config());
        let mut observation = connor(2_000, "no, I am waiting for the migration");
        observation.dialogue_reply_to_other = true;
        observation.other_active_speakers = 1;
        let decision = machine.observe(&observation);
        assert_eq!(decision.addressee, AddresseeClass::ConnorToOtherPerson);
        assert_eq!(decision.state, ParticipationState::HumanToHuman);
        assert!(!decision.should_respond);
    }

    #[test]
    fn an_open_exchange_does_not_override_a_human_dialogue_reply() {
        let mut machine = AwarenessStateMachine::new(config());
        let mut invitation = connor(1_000, "Eevee, check the migration");
        invitation.explicit_evee_invocation = true;
        assert!(machine.observe(&invitation).should_respond);

        let mut reply = connor(2_000, "no, I am waiting for the migration");
        reply.continues_evee_exchange = true;
        reply.dialogue_reply_to_other = true;
        reply.other_active_speakers = 1;
        let decision = machine.observe(&reply);
        assert_eq!(decision.addressee, AddresseeClass::ConnorToOtherPerson);
        assert_eq!(decision.state, ParticipationState::HumanToHuman);
        assert!(!decision.should_respond);
    }

    #[test]
    fn an_open_exchange_does_not_override_clear_thinking_aloud() {
        let mut machine = AwarenessStateMachine::new(config());
        let mut invitation = connor(1_000, "Eevee, check the migration");
        invitation.explicit_evee_invocation = true;
        assert!(machine.observe(&invitation).should_respond);

        let mut thought = connor(2_000, "why the hell is this returning null");
        thought.continues_evee_exchange = true;
        thought.self_directed_markers = true;
        let decision = machine.observe(&thought);
        assert_eq!(decision.addressee, AddresseeClass::ConnorThinkingAloud);
        assert_eq!(decision.state, ParticipationState::ThinkingAloud);
        assert!(!decision.should_respond);
    }

    #[test]
    fn an_explicit_invocation_overrides_the_prior_human_conversation() {
        let mut machine = AwarenessStateMachine::new(config());
        let mut discussion = connor(1_000, "no, I am waiting for the migration");
        discussion.dialogue_reply_to_other = true;
        discussion.other_active_speakers = 1;
        assert!(!machine.observe(&discussion).should_respond);

        let mut invocation = connor(2_000, "Eevee, what do you think?");
        invocation.explicit_evee_invocation = true;
        invocation.dialogue_reply_to_other = true;
        invocation.other_active_speakers = 1;
        let decision = machine.observe(&invocation);
        assert_eq!(decision.addressee, AddresseeClass::ConnorToEevee);
        assert_eq!(decision.state, ParticipationState::Invited);
        assert!(decision.should_respond);
    }

    #[test]
    fn playback_never_invites_itself() {
        let mut machine = AwarenessStateMachine::new(config());
        let mut observation = connor(3_000, "Eevee, say yes");
        observation.source = AudioSource::Television;
        observation.explicit_evee_invocation = true;
        let decision = machine.observe(&observation);
        assert_eq!(decision.addressee, AddresseeClass::NonConnorSpeech);
        assert!(!decision.should_respond);
    }

    #[test]
    fn verified_invocation_joins_prior_context() {
        let mut machine = AwarenessStateMachine::new(config());
        let mut discussion = connor(1_000, "the migration is still running");
        discussion.dialogue_reply_to_other = true;
        discussion.other_active_speakers = 1;
        machine.observe(&discussion);

        let mut invocation = connor(2_000, "Eevee");
        invocation.explicit_evee_invocation = true;
        let decision = machine.observe(&invocation);
        assert_eq!(decision.state, ParticipationState::Invited);
        assert!(decision.should_respond);
        assert_eq!(machine.ambient_turns_observed(), 2);
    }

    #[test]
    fn another_person_saying_eevee_does_not_invite_her() {
        let mut machine = AwarenessStateMachine::new(config());
        let mut observation = connor(1_000, "Eevee");
        observation.speaker = SpeakerClass::OtherPerson;
        observation.explicit_evee_invocation = true;
        let decision = machine.observe(&observation);
        assert_eq!(decision.addressee, AddresseeClass::NonConnorSpeech);
        assert!(!decision.should_respond);
    }

    #[test]
    fn weak_speaker_match_fails_silent() {
        let mut machine = AwarenessStateMachine::new(config());
        let mut observation = connor(1_000, "Eevee");
        observation.speaker_confidence = 84;
        observation.explicit_evee_invocation = true;
        let decision = machine.observe(&observation);
        assert_eq!(decision.addressee, AddresseeClass::Uncertain);
        assert!(!decision.should_respond);
    }

    #[test]
    fn emergency_arming_is_always_silent() {
        let mut machine = AwarenessStateMachine::new(config());
        machine.set_emergency_armed(true);
        let mut observation = connor(1_000, "Eevee");
        observation.explicit_evee_invocation = true;
        let decision = machine.observe(&observation);
        assert_eq!(decision.state, ParticipationState::EmergencyArmed);
        assert!(!decision.should_respond);
    }

    #[test]
    fn inactive_emergency_overlay_does_not_erase_a_live_addressed_exchange() {
        let mut machine = AwarenessStateMachine::new(config());
        let mut invitation = connor(1_000, "Eevee, check the migration");
        invitation.explicit_evee_invocation = true;
        assert!(machine.observe(&invitation).should_respond);

        // The emergency gate reports its inactive overlay before every normal
        // addressee observation. That report must be a no-op, not a reset.
        machine.set_emergency_armed(false);
        assert_eq!(machine.state(), ParticipationState::Addressed);

        let mut continuation = connor(2_000, "and tell me when it finishes");
        continuation.continues_evee_exchange = true;
        let decision = machine.observe(&continuation);
        assert_eq!(decision.addressee, AddresseeClass::ConnorToEevee);
        assert_eq!(decision.state, ParticipationState::Addressed);
        assert!(decision.should_respond);
    }

    #[test]
    fn disarming_an_emergency_closes_the_stale_participation_session() {
        let mut machine = AwarenessStateMachine::new(config());
        let mut invitation = connor(1_000, "Eevee, check the migration");
        invitation.explicit_evee_invocation = true;
        assert!(machine.observe(&invitation).should_respond);

        machine.set_emergency_armed(true);
        machine.set_emergency_armed(true);
        assert_eq!(machine.state(), ParticipationState::EmergencyArmed);
        assert!(!machine.justify_interruption().should_respond);

        machine.set_emergency_armed(false);
        assert_eq!(machine.state(), ParticipationState::ObserveOnly);

        let mut stale_continuation = connor(2_000, "and tell me when it finishes");
        stale_continuation.continues_evee_exchange = true;
        let decision = machine.observe(&stale_continuation);
        assert_eq!(decision.addressee, AddresseeClass::Uncertain);
        assert!(!decision.should_respond);
    }

    #[test]
    fn uncalibrated_ranges_are_rejected() {
        assert!(AwarenessConfig::calibrated(101, 80, 1).is_none());
        assert!(AwarenessConfig::calibrated(80, 101, 1).is_none());
        assert!(AwarenessConfig::calibrated(80, 80, 0).is_none());
    }
}
