use serde::{Deserialize, Serialize};

pub mod awareness;
pub mod emergency;
pub mod intent_gate;
pub mod interruption;
pub mod pipeline;
pub mod preroll;
pub mod retention;
#[cfg(feature = "silero-vad")]
pub mod silero_vad;
pub mod source;
pub mod wake;
pub use awareness::{
    AddresseeClass, AmbientObservation, AudioSource, AwarenessConfig, AwarenessStateMachine,
    ParticipationDecision, ParticipationState, SpeakerClass,
};
pub use emergency::{
    EmergencyController, EmergencyState, EmergencyTransport, MockEmergencyTransport,
};
pub use intent_gate::{WakeIntent, classify};
pub use interruption::{
    BargeInAction, InterruptionDecision, ReflexController, ReflexDecision,
    ReviewedInterruptionCalibrationReceipt,
};
pub use preroll::{DEFAULT_PREROLL_MS, DETECTOR_SAMPLE_RATE, PrerollBuffer};
pub use retention::{ContextBuffer, ContextRecord, PromotionReason};
#[cfg(feature = "silero-vad")]
pub use silero_vad::{SileroVad, SileroVadConfig};
pub use source::{ReviewedSourceCalibrationReceipt, SourceCalibration};
pub use wake::{
    UnavailableDetector, WakeEvent, WakeListener, WakePhrase, WakeWordDetector, WakeWordError,
};

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub struct VoiceTranscript {
    pub text: String,
    pub provider: String,
    pub confidence: Option<u8>,
}

impl VoiceTranscript {
    pub fn new(
        text: impl Into<String>,
        provider: impl Into<String>,
        confidence: Option<u8>,
    ) -> Result<Self, String> {
        let text = text.into().trim().to_string();
        let provider = provider.into().trim().to_string();

        if text.is_empty() {
            return Err("Voice transcript was empty".to_string());
        }

        if provider.is_empty() {
            return Err("Voice transcript provider was not identified".to_string());
        }

        Ok(Self {
            text,
            provider,
            confidence,
        })
    }
}

pub trait VoiceTranscriptProvider: Send + Sync {
    fn accept_transcript(&self, transcript: VoiceTranscript) -> Result<VoiceTranscript, String>;
}

pub const EEVEE_VOICE_PIPELINE: &str = "eevee_voice_pipeline";

#[derive(Clone, Debug, Default)]
pub struct EeveeVoiceTranscriptProvider;

impl VoiceTranscriptProvider for EeveeVoiceTranscriptProvider {
    fn accept_transcript(&self, transcript: VoiceTranscript) -> Result<VoiceTranscript, String> {
        if transcript.provider != EEVEE_VOICE_PIPELINE {
            return Err(format!(
                "Unsupported voice transcript provider: {}",
                transcript.provider
            ));
        }

        Ok(transcript)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transcript_requires_text() {
        assert!(VoiceTranscript::new(" ", EEVEE_VOICE_PIPELINE, None).is_err());
    }

    #[test]
    fn eevee_provider_accepts_pipeline_transcript() {
        let transcript =
            VoiceTranscript::new("show status", EEVEE_VOICE_PIPELINE, Some(88)).unwrap();
        let provider = EeveeVoiceTranscriptProvider;

        assert_eq!(
            provider.accept_transcript(transcript.clone()),
            Ok(transcript)
        );
    }

    #[test]
    fn eevee_provider_rejects_unknown_provider() {
        let transcript = VoiceTranscript::new("show status", "unknown", None).unwrap();
        let provider = EeveeVoiceTranscriptProvider;

        assert!(provider.accept_transcript(transcript).is_err());
    }
}
