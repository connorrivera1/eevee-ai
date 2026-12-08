//! Silero v6 ONNX adapter for the replaceable local VAD seam.
//!
//! The model is bundled by the optional `silero` crate, but this adapter is not
//! enabled in the default build. A configuration can only be constructed with
//! a voice-benchmark receipt; the probability and end-of-turn thresholds must
//! come from Connor's real-room calibration rather than a library example.

use crate::pipeline::{SpeechActivityDetector, SuppressedAudio, VadObservation};

#[derive(Clone, Debug, PartialEq)]
pub struct SileroVadConfig {
    pub benchmark_receipt: String,
    pub speech_probability_threshold: f32,
    pub end_silence_frames: u16,
}

impl SileroVadConfig {
    pub fn from_voice_bench(
        benchmark_receipt: impl Into<String>,
        speech_probability_threshold: f32,
        end_silence_frames: u16,
    ) -> Result<Self, &'static str> {
        let benchmark_receipt = benchmark_receipt.into();
        if benchmark_receipt.trim().is_empty() {
            return Err("an EEVEE-VOICE-BENCH receipt is required");
        }
        if !speech_probability_threshold.is_finite()
            || !(0.0..=1.0).contains(&speech_probability_threshold)
            || speech_probability_threshold == 0.0
            || speech_probability_threshold == 1.0
            || end_silence_frames == 0
        {
            return Err("Silero VAD calibration is out of range");
        }
        Ok(Self {
            benchmark_receipt,
            speech_probability_threshold,
            end_silence_frames,
        })
    }
}

pub struct SileroVad {
    session: silero::Session,
    stream: silero::StreamState,
    sample_rate: silero::SampleRate,
    config: SileroVadConfig,
    speech_active: bool,
    silence_frames: u16,
}

impl std::fmt::Debug for SileroVad {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SileroVad")
            .field("sample_rate", &self.sample_rate)
            .field("config", &self.config)
            .field("speech_active", &self.speech_active)
            .field("silence_frames", &self.silence_frames)
            .finish_non_exhaustive()
    }
}

impl SileroVad {
    pub fn bundled(config: SileroVadConfig, sample_rate_hz: u32) -> Result<Self, String> {
        let sample_rate = supported_sample_rate(sample_rate_hz)?;
        let session = silero::Session::bundled()
            .map_err(|error| format!("Silero model could not load: {error}"))?;
        Ok(Self {
            session,
            stream: silero::StreamState::new(sample_rate),
            sample_rate,
            config,
            speech_active: false,
            silence_frames: 0,
        })
    }

    pub fn reset(&mut self) {
        self.stream.reset();
        self.speech_active = false;
        self.silence_frames = 0;
    }

    pub const fn model_version() -> &'static str {
        silero::VERSION
    }
}

impl SpeechActivityDetector for SileroVad {
    fn detect(&mut self, audio: &SuppressedAudio) -> Result<VadObservation, String> {
        let sample_rate = supported_sample_rate(audio.sample_rate)?;
        if sample_rate != self.sample_rate {
            self.sample_rate = sample_rate;
            self.stream.set_sample_rate(sample_rate);
            self.speech_active = false;
            self.silence_frames = 0;
        }
        let samples: Vec<f32> = audio
            .pcm_mono_i16
            .iter()
            .map(|sample| f32::from(*sample) / 32_768.0)
            .collect();
        let probabilities = self
            .session
            .process_stream(&mut self.stream, &samples)
            .map_err(|error| format!("Silero inference failed: {error}"))?;
        let was_active = self.speech_active;
        let mut saw_speech = false;
        let mut turn_complete = false;
        let mut maximum_probability = 0.0f32;
        for probability in probabilities {
            maximum_probability = maximum_probability.max(*probability);
            if *probability >= self.config.speech_probability_threshold {
                saw_speech = true;
                self.speech_active = true;
                self.silence_frames = 0;
            } else if self.speech_active {
                self.silence_frames = self.silence_frames.saturating_add(1);
                if self.silence_frames >= self.config.end_silence_frames {
                    self.speech_active = false;
                    self.silence_frames = 0;
                    turn_complete = true;
                }
            }
        }
        Ok(VadObservation {
            // The end-of-turn silence belongs to the utterance it closes. This
            // keeps the completed buffered turn on the recognition path.
            speech_present: saw_speech || was_active || self.speech_active,
            confidence: (maximum_probability.clamp(0.0, 1.0) * 100.0).round() as u8,
            turn_complete,
        })
    }
}

fn supported_sample_rate(sample_rate_hz: u32) -> Result<silero::SampleRate, String> {
    match sample_rate_hz {
        8_000 => Ok(silero::SampleRate::Rate8k),
        16_000 => Ok(silero::SampleRate::Rate16k),
        value => Err(format!(
            "Silero VAD requires 8000 or 16000 Hz PCM, got {value}"
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> SileroVadConfig {
        // Fixture values exercise mechanics only. Production construction must
        // carry the digest of Connor's calibrated real-room receipt.
        SileroVadConfig::from_voice_bench("voice-bench-fixture-only", 0.5, 4).unwrap()
    }

    #[test]
    fn calibration_receipt_and_valid_ranges_are_mandatory() {
        assert!(SileroVadConfig::from_voice_bench("", 0.5, 4).is_err());
        assert!(SileroVadConfig::from_voice_bench("receipt", 0.0, 4).is_err());
        assert!(SileroVadConfig::from_voice_bench("receipt", 1.0, 4).is_err());
        assert!(SileroVadConfig::from_voice_bench("receipt", 0.5, 0).is_err());
    }

    #[test]
    fn bundled_model_loads_and_silence_stays_silent() {
        let mut vad = SileroVad::bundled(config(), 16_000).unwrap();
        let audio = SuppressedAudio {
            pcm_mono_i16: vec![0; 16_000],
            sample_rate: 16_000,
        };
        let observation = vad.detect(&audio).unwrap();
        assert!(!observation.speech_present);
        assert!(!observation.turn_complete);
        assert!(observation.confidence < 50);
    }

    #[test]
    fn unsupported_sample_rate_is_rejected_without_resampling_secretly() {
        let mut vad = SileroVad::bundled(config(), 16_000).unwrap();
        let error = vad
            .detect(&SuppressedAudio {
                pcm_mono_i16: vec![0; 480],
                sample_rate: 48_000,
            })
            .unwrap_err();
        assert!(error.contains("8000 or 16000"));
    }
}
