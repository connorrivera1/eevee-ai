//! Replaceable local-first ambient voice pipeline.
//!
//! Audio cannot reach recognition until local noise suppression and VAD accept
//! it. A transcript cannot reach Eevee's cognition until speaker, source, and
//! addressee state permit a response. Ambient context has a separate structured
//! sink, so observing the room never implies answering it.

use serde::{Deserialize, Serialize};

use crate::awareness::{
    AmbientObservation, AudioSource, AwarenessStateMachine, ParticipationDecision, SpeakerClass,
};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AudioSegment {
    pub id: String,
    pub observed_at_ms: u64,
    pub sample_rate: u32,
    pub pcm_mono_i16: Vec<i16>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SuppressedAudio {
    pub pcm_mono_i16: Vec<i16>,
    pub sample_rate: u32,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub struct VadObservation {
    pub speech_present: bool,
    pub confidence: u8,
    pub turn_complete: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub struct SpeakerObservation {
    pub speaker: SpeakerClass,
    pub confidence: u8,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub struct SourceObservation {
    pub source: AudioSource,
    pub confidence: u8,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub struct RecognitionResult {
    pub text: String,
    pub confidence: u8,
    pub provider: String,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Deserialize, Serialize)]
pub struct AddresseeFeatures {
    pub explicit_evee_invocation: bool,
    pub explicit_direct_request: bool,
    pub continues_evee_exchange: bool,
    pub dialogue_reply_to_other: bool,
    pub self_directed_markers: bool,
    pub other_active_speakers: u8,
}

pub trait NoiseSuppressor: Send {
    fn suppress(&mut self, segment: &AudioSegment) -> Result<SuppressedAudio, String>;
}

pub trait SpeechActivityDetector: Send {
    fn detect(&mut self, audio: &SuppressedAudio) -> Result<VadObservation, String>;
}

pub trait SpeakerIdentifier: Send {
    fn identify(&mut self, audio: &SuppressedAudio) -> Result<SpeakerObservation, String>;
}

pub trait AudioSourceClassifier: Send {
    fn classify_source(&mut self, audio: &SuppressedAudio) -> Result<SourceObservation, String>;
}

pub trait StreamingRecognizer: Send {
    fn recognize(&mut self, audio: &SuppressedAudio) -> Result<RecognitionResult, String>;
}

pub trait AddresseeFeatureExtractor: Send {
    fn extract(
        &mut self,
        transcript: &RecognitionResult,
        speaker: SpeakerObservation,
        source: SourceObservation,
    ) -> Result<AddresseeFeatures, String>;
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub struct StructuredRoomTurn {
    pub segment_id: String,
    pub observation: AmbientObservation,
    pub provider: String,
}

pub trait AmbientContextSink: Send {
    fn observe_context(&mut self, turn: &StructuredRoomTurn) -> Result<(), String>;
}

pub trait CognitionIngress: Send {
    fn submit_addressed_turn(&mut self, turn: &StructuredRoomTurn) -> Result<(), String>;
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PipelineStop {
    NoSpeech,
    NoiseSuppressionUnavailable,
    VadUnavailable,
    RecognitionUnavailable,
    ContextRecorded,
    AddressedTurnSubmitted,
    CognitionUnavailable,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub struct PipelineOutcome {
    pub stop: PipelineStop,
    pub decision: Option<ParticipationDecision>,
    pub diagnostic: Option<String>,
}

pub struct ModularVoicePipeline<N, V, S, O, R, A, C, G> {
    noise_suppressor: N,
    vad: V,
    speaker_identifier: S,
    source_classifier: O,
    recognizer: R,
    addressee_features: A,
    awareness: AwarenessStateMachine,
    context_sink: C,
    cognition: G,
}

impl<N, V, S, O, R, A, C, G> ModularVoicePipeline<N, V, S, O, R, A, C, G>
where
    N: NoiseSuppressor,
    V: SpeechActivityDetector,
    S: SpeakerIdentifier,
    O: AudioSourceClassifier,
    R: StreamingRecognizer,
    A: AddresseeFeatureExtractor,
    C: AmbientContextSink,
    G: CognitionIngress,
{
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        noise_suppressor: N,
        vad: V,
        speaker_identifier: S,
        source_classifier: O,
        recognizer: R,
        addressee_features: A,
        awareness: AwarenessStateMachine,
        context_sink: C,
        cognition: G,
    ) -> Self {
        Self {
            noise_suppressor,
            vad,
            speaker_identifier,
            source_classifier,
            recognizer,
            addressee_features,
            awareness,
            context_sink,
            cognition,
        }
    }

    pub fn process(&mut self, segment: &AudioSegment) -> PipelineOutcome {
        if segment.id.trim().is_empty()
            || segment.sample_rate == 0
            || segment.pcm_mono_i16.is_empty()
        {
            return PipelineOutcome {
                stop: PipelineStop::NoiseSuppressionUnavailable,
                decision: None,
                diagnostic: Some("invalid audio segment".into()),
            };
        }
        let audio = match self.noise_suppressor.suppress(segment) {
            Ok(audio) => audio,
            Err(error) => {
                return PipelineOutcome {
                    stop: PipelineStop::NoiseSuppressionUnavailable,
                    decision: None,
                    diagnostic: Some(error),
                };
            }
        };
        let vad = match self.vad.detect(&audio) {
            Ok(vad) => vad,
            Err(error) => {
                return PipelineOutcome {
                    stop: PipelineStop::VadUnavailable,
                    decision: None,
                    diagnostic: Some(error),
                };
            }
        };
        if !vad.speech_present {
            let decision = self
                .awareness
                .observe(&AmbientObservation::silence(segment.observed_at_ms));
            return PipelineOutcome {
                stop: PipelineStop::NoSpeech,
                decision: Some(decision),
                diagnostic: None,
            };
        }

        // Identification happens before recognition. A failed classifier does
        // not become Connor; it becomes Unknown and can only feed local context.
        let speaker = self
            .speaker_identifier
            .identify(&audio)
            .unwrap_or(SpeakerObservation {
                speaker: SpeakerClass::Unknown,
                confidence: 0,
            });
        let source = self
            .source_classifier
            .classify_source(&audio)
            .unwrap_or(SourceObservation {
                source: AudioSource::Unknown,
                confidence: 0,
            });
        let transcript = match self.recognizer.recognize(&audio) {
            Ok(transcript) if !transcript.text.trim().is_empty() => transcript,
            Ok(_) => {
                return PipelineOutcome {
                    stop: PipelineStop::RecognitionUnavailable,
                    decision: None,
                    diagnostic: Some("recognizer returned an empty transcript".into()),
                };
            }
            Err(error) => {
                return PipelineOutcome {
                    stop: PipelineStop::RecognitionUnavailable,
                    decision: None,
                    diagnostic: Some(error),
                };
            }
        };
        let features = self
            .addressee_features
            .extract(&transcript, speaker, source)
            .unwrap_or_default();
        let observation = AmbientObservation {
            observed_at_ms: segment.observed_at_ms,
            speech_present: true,
            speaker: speaker.speaker,
            speaker_confidence: speaker.confidence,
            source: source.source,
            source_confidence: source.confidence,
            transcript: Some(transcript.text.clone()),
            transcript_confidence: transcript.confidence,
            explicit_evee_invocation: features.explicit_evee_invocation,
            explicit_direct_request: features.explicit_direct_request,
            continues_evee_exchange: features.continues_evee_exchange,
            dialogue_reply_to_other: features.dialogue_reply_to_other,
            self_directed_markers: features.self_directed_markers,
            other_active_speakers: features.other_active_speakers,
            turn_complete: vad.turn_complete,
        };
        let decision = self.awareness.observe(&observation);
        let turn = StructuredRoomTurn {
            segment_id: segment.id.clone(),
            observation,
            provider: transcript.provider,
        };
        if let Err(error) = self.context_sink.observe_context(&turn) {
            return PipelineOutcome {
                stop: PipelineStop::ContextRecorded,
                decision: Some(decision),
                diagnostic: Some(format!("ambient context sink failed: {error}")),
            };
        }
        if !decision.should_respond {
            return PipelineOutcome {
                stop: PipelineStop::ContextRecorded,
                decision: Some(decision),
                diagnostic: None,
            };
        }
        match self.cognition.submit_addressed_turn(&turn) {
            Ok(()) => PipelineOutcome {
                stop: PipelineStop::AddressedTurnSubmitted,
                decision: Some(decision),
                diagnostic: None,
            },
            Err(error) => PipelineOutcome {
                stop: PipelineStop::CognitionUnavailable,
                decision: Some(decision),
                diagnostic: Some(error),
            },
        }
    }

    pub fn into_parts(self) -> (C, G, AwarenessStateMachine) {
        (self.context_sink, self.cognition, self.awareness)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use crate::awareness::{AddresseeClass, AwarenessConfig, ParticipationState};

    use super::*;

    #[derive(Clone)]
    struct Fixture {
        speech: bool,
        speaker: SpeakerObservation,
        source: SourceObservation,
        transcript: RecognitionResult,
        features: AddresseeFeatures,
        calls: Arc<Mutex<Vec<&'static str>>>,
    }

    impl NoiseSuppressor for Fixture {
        fn suppress(&mut self, segment: &AudioSegment) -> Result<SuppressedAudio, String> {
            self.calls.lock().unwrap().push("noise");
            Ok(SuppressedAudio {
                pcm_mono_i16: segment.pcm_mono_i16.clone(),
                sample_rate: segment.sample_rate,
            })
        }
    }
    impl SpeechActivityDetector for Fixture {
        fn detect(&mut self, _audio: &SuppressedAudio) -> Result<VadObservation, String> {
            self.calls.lock().unwrap().push("vad");
            Ok(VadObservation {
                speech_present: self.speech,
                confidence: 99,
                turn_complete: true,
            })
        }
    }
    impl SpeakerIdentifier for Fixture {
        fn identify(&mut self, _audio: &SuppressedAudio) -> Result<SpeakerObservation, String> {
            self.calls.lock().unwrap().push("speaker");
            Ok(self.speaker)
        }
    }
    impl AudioSourceClassifier for Fixture {
        fn classify_source(
            &mut self,
            _audio: &SuppressedAudio,
        ) -> Result<SourceObservation, String> {
            self.calls.lock().unwrap().push("source");
            Ok(self.source)
        }
    }
    impl StreamingRecognizer for Fixture {
        fn recognize(&mut self, _audio: &SuppressedAudio) -> Result<RecognitionResult, String> {
            self.calls.lock().unwrap().push("stt");
            Ok(self.transcript.clone())
        }
    }
    impl AddresseeFeatureExtractor for Fixture {
        fn extract(
            &mut self,
            _transcript: &RecognitionResult,
            _speaker: SpeakerObservation,
            _source: SourceObservation,
        ) -> Result<AddresseeFeatures, String> {
            self.calls.lock().unwrap().push("addressee");
            Ok(self.features)
        }
    }

    #[derive(Default)]
    struct Sink {
        context: Vec<StructuredRoomTurn>,
    }
    impl AmbientContextSink for Sink {
        fn observe_context(&mut self, turn: &StructuredRoomTurn) -> Result<(), String> {
            self.context.push(turn.clone());
            Ok(())
        }
    }
    #[derive(Default)]
    struct Brain {
        turns: Vec<StructuredRoomTurn>,
    }
    impl CognitionIngress for Brain {
        fn submit_addressed_turn(&mut self, turn: &StructuredRoomTurn) -> Result<(), String> {
            self.turns.push(turn.clone());
            Ok(())
        }
    }

    fn fixture() -> Fixture {
        Fixture {
            speech: true,
            speaker: SpeakerObservation {
                speaker: SpeakerClass::Connor,
                confidence: 98,
            },
            source: SourceObservation {
                source: AudioSource::LiveRoom,
                confidence: 99,
            },
            transcript: RecognitionResult {
                text: "Eevee, check the migration".into(),
                confidence: 96,
                provider: "local-test-stt".into(),
            },
            features: AddresseeFeatures {
                explicit_evee_invocation: true,
                explicit_direct_request: true,
                ..AddresseeFeatures::default()
            },
            calls: Arc::new(Mutex::new(Vec::new())),
        }
    }

    fn segment() -> AudioSegment {
        AudioSegment {
            id: "segment-1".into(),
            observed_at_ms: 1_000,
            sample_rate: 16_000,
            pcm_mono_i16: vec![1; 320],
        }
    }

    fn awareness() -> AwarenessStateMachine {
        AwarenessStateMachine::new(AwarenessConfig::calibrated(90, 90, 30_000).unwrap())
    }

    fn pipeline(
        fixture: Fixture,
    ) -> ModularVoicePipeline<Fixture, Fixture, Fixture, Fixture, Fixture, Fixture, Sink, Brain>
    {
        ModularVoicePipeline::new(
            fixture.clone(),
            fixture.clone(),
            fixture.clone(),
            fixture.clone(),
            fixture.clone(),
            fixture,
            awareness(),
            Sink::default(),
            Brain::default(),
        )
    }

    #[test]
    fn no_speech_never_reaches_identity_stt_or_cognition() {
        let mut value = fixture();
        value.speech = false;
        let calls = Arc::clone(&value.calls);
        let mut pipeline = pipeline(value);
        let outcome = pipeline.process(&segment());
        assert_eq!(outcome.stop, PipelineStop::NoSpeech);
        assert_eq!(*calls.lock().unwrap(), vec!["noise", "vad"]);
        let (context, brain, _) = pipeline.into_parts();
        assert!(context.context.is_empty());
        assert!(brain.turns.is_empty());
    }

    #[test]
    fn pipeline_order_is_local_gate_before_recognition() {
        let value = fixture();
        let calls = Arc::clone(&value.calls);
        let mut pipeline = pipeline(value);
        pipeline.process(&segment());
        assert_eq!(
            *calls.lock().unwrap(),
            vec!["noise", "vad", "speaker", "source", "stt", "addressee"]
        );
    }

    #[test]
    fn addressed_connor_turn_reaches_context_and_one_unified_brain() {
        let mut pipeline = pipeline(fixture());
        let outcome = pipeline.process(&segment());
        assert_eq!(outcome.stop, PipelineStop::AddressedTurnSubmitted);
        assert_eq!(
            outcome.decision.as_ref().unwrap().addressee,
            AddresseeClass::ConnorToEevee
        );
        let (context, brain, awareness) = pipeline.into_parts();
        assert_eq!(context.context.len(), 1);
        assert_eq!(brain.turns.len(), 1);
        assert_eq!(awareness.state(), ParticipationState::Addressed);
    }

    #[test]
    fn television_is_context_but_never_cognition() {
        let mut value = fixture();
        value.source = SourceObservation {
            source: AudioSource::Television,
            confidence: 99,
        };
        let mut pipeline = pipeline(value);
        let outcome = pipeline.process(&segment());
        assert_eq!(outcome.stop, PipelineStop::ContextRecorded);
        assert!(!outcome.decision.unwrap().should_respond);
        let (context, brain, _) = pipeline.into_parts();
        assert_eq!(context.context.len(), 1);
        assert!(brain.turns.is_empty());
    }

    #[test]
    fn unknown_speaker_is_context_and_fails_silent() {
        let mut value = fixture();
        value.speaker = SpeakerObservation {
            speaker: SpeakerClass::Unknown,
            confidence: 0,
        };
        let mut pipeline = pipeline(value);
        let outcome = pipeline.process(&segment());
        assert_eq!(outcome.stop, PipelineStop::ContextRecorded);
        assert_eq!(
            outcome.decision.unwrap().addressee,
            AddresseeClass::Uncertain
        );
        let (_, brain, _) = pipeline.into_parts();
        assert!(brain.turns.is_empty());
    }
}
