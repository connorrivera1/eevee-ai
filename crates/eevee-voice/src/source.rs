//! Reviewed, replaceable classification of microphone audio provenance.
//!
//! The feature extractor is intentionally small and local. It does not decide
//! that a turn is live-room speech by itself. A non-`Unknown` result is possible
//! only after a reviewed EEVEE-VOICE-BENCH calibration supplies the operating
//! point for Connor's real room. Missing, malformed, ambiguous, or out-of-range
//! evidence stays `Unknown`.

use serde::{Deserialize, Serialize};

use crate::awareness::AudioSource;
use crate::pipeline::SourceObservation;

pub const SOURCE_FEATURE_EXTRACTOR: &str = "eevee-spectral-temporal-v1-16khz";
pub const SOURCE_FEATURE_DIMENSIONS: usize = 24;
pub const SOURCE_SAMPLE_RATE: u32 = 16_000;
const MAX_ANALYSIS_SECONDS: usize = 8;
const REQUIRED_SOURCES: [AudioSource; 4] = [
    AudioSource::LiveRoom,
    AudioSource::Television,
    AudioSource::VideoPlayback,
    AudioSource::Music,
];
const FREQUENCIES_HZ: [f64; 16] = [
    125.0, 250.0, 375.0, 500.0, 750.0, 1_000.0, 1_500.0, 2_000.0, 2_500.0, 3_000.0, 3_500.0,
    4_000.0, 4_750.0, 5_500.0, 6_250.0, 7_000.0,
];

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SourceCalibrationEnvironment {
    pub name: String,
    pub version: String,
    pub stable: bool,
    pub owner_consent: bool,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SourceClassOperatingPoint {
    pub source: AudioSource,
    pub centroid: Vec<f32>,
    pub minimum_similarity: f32,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SourceCalibration {
    pub benchmark_receipt: String,
    pub feature_extractor: String,
    pub feature_mean: Vec<f32>,
    pub feature_scale: Vec<f32>,
    pub classes: Vec<SourceClassOperatingPoint>,
    pub minimum_margin: f32,
    pub minimum_audio_ms: u32,
}

impl SourceCalibration {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.benchmark_receipt.trim().is_empty()
            || self.feature_extractor != SOURCE_FEATURE_EXTRACTOR
            || self.feature_mean.len() != SOURCE_FEATURE_DIMENSIONS
            || self.feature_scale.len() != SOURCE_FEATURE_DIMENSIONS
            || self.classes.len() != REQUIRED_SOURCES.len()
            || !finite_slice(&self.feature_mean)
            || !finite_slice(&self.feature_scale)
            || self.feature_scale.iter().any(|value| *value < 0.0)
            || !self.minimum_margin.is_finite()
            || !(0.0..=2.0).contains(&self.minimum_margin)
            || self.minimum_audio_ms == 0
            || self.minimum_audio_ms > (MAX_ANALYSIS_SECONDS as u32) * 1_000
        {
            return Err("voice source calibration is invalid");
        }
        for required in REQUIRED_SOURCES {
            if self
                .classes
                .iter()
                .filter(|entry| entry.source == required)
                .count()
                != 1
            {
                return Err("voice source calibration classes are incomplete");
            }
        }
        for class in &self.classes {
            if !REQUIRED_SOURCES.contains(&class.source)
                || class.centroid.len() != SOURCE_FEATURE_DIMENSIONS
                || !finite_slice(&class.centroid)
                || !class.minimum_similarity.is_finite()
                || !(-1.0..=1.0).contains(&class.minimum_similarity)
                || !is_unit(&class.centroid)
            {
                return Err("voice source class operating point is invalid");
            }
        }
        Ok(())
    }

    pub fn classify_pcm(&self, pcm_mono_i16: &[i16], sample_rate: u32) -> SourceObservation {
        if self.validate().is_err() || sample_rate == 0 {
            return unknown();
        }
        let required_samples =
            ((sample_rate as u64) * (self.minimum_audio_ms as u64)).div_ceil(1_000) as usize;
        if pcm_mono_i16.len() < required_samples {
            return unknown();
        }
        // Calibration evaluates exact, empirical time windows. Always use the
        // same trailing window at runtime so a longer utterance cannot change
        // the feature distribution solely because it contains more samples.
        let analysis = &pcm_mono_i16[pcm_mono_i16.len() - required_samples..];
        let Some(features) = extract_source_features(analysis, sample_rate) else {
            return unknown();
        };
        self.classify_features(&features)
    }

    pub fn classify_features(&self, features: &[f32]) -> SourceObservation {
        if self.validate().is_err()
            || features.len() != SOURCE_FEATURE_DIMENSIONS
            || !finite_slice(features)
        {
            return unknown();
        }
        let standardized: Vec<f32> = features
            .iter()
            .zip(&self.feature_mean)
            .zip(&self.feature_scale)
            .map(|((&value, &mean), &scale)| {
                if scale <= f32::EPSILON {
                    // A feature that did not vary in the reviewed calibration
                    // set carries no source information. Ignore it instead of
                    // making an otherwise valid calibration impossible.
                    0.0
                } else {
                    (value - mean) / scale
                }
            })
            .collect();
        let Some(unit) = normalise(&standardized) else {
            return unknown();
        };
        let mut scored: Vec<_> = self
            .classes
            .iter()
            .map(|class| (class, cosine(&unit, &class.centroid)))
            .collect();
        scored.sort_by(|left, right| right.1.total_cmp(&left.1));
        let Some((best_class, best_similarity)) = scored.first().copied() else {
            return unknown();
        };
        let runner_up = scored.get(1).map_or(-1.0, |entry| entry.1);
        if best_similarity < best_class.minimum_similarity
            || best_similarity - runner_up < self.minimum_margin
        {
            return unknown();
        }
        // Confidence is categorical here. The reviewed operating point owns
        // the numeric thresholds; crossing both means this local classifier
        // made a calibrated decision, not that cosine is a probability.
        SourceObservation {
            source: best_class.source,
            confidence: 100,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ReviewedSourceCalibrationReceipt {
    pub schema_version: u16,
    pub suite_id: String,
    pub status: String,
    pub environment: SourceCalibrationEnvironment,
    pub recording_set_sha256: String,
    pub acceptance_sha256: String,
    pub derivation_sha256: String,
    pub reviewed_at_unix_ms: u64,
    pub reviewed_by_owner: bool,
    pub case_count: usize,
    pub required_sources: Vec<AudioSource>,
    pub calibration: SourceCalibration,
}

impl ReviewedSourceCalibrationReceipt {
    pub fn into_calibration(self) -> Result<SourceCalibration, &'static str> {
        if self.schema_version != 1
            || self.suite_id != "eevee_voice_source_calibration"
            || self.status != "reviewed"
            || !self.environment.stable
            || !self.environment.owner_consent
            || self.environment.name.trim().is_empty()
            || self.environment.version.trim().is_empty()
            || !canonical_sha256(&self.recording_set_sha256)
            || !canonical_sha256(&self.acceptance_sha256)
            || !canonical_sha256(&self.derivation_sha256)
            || self.reviewed_at_unix_ms == 0
            || !self.reviewed_by_owner
            || self.case_count < REQUIRED_SOURCES.len() * 2
            || self.required_sources.len() != REQUIRED_SOURCES.len()
            || REQUIRED_SOURCES.iter().any(|source| {
                self.required_sources
                    .iter()
                    .filter(|observed| *observed == source)
                    .count()
                    != 1
            })
            || self.calibration.benchmark_receipt != format!("sha256:{}", self.acceptance_sha256)
        {
            return Err("reviewed voice source calibration receipt is invalid");
        }
        self.calibration.validate()?;
        Ok(self.calibration)
    }
}

pub fn extract_source_features(pcm_mono_i16: &[i16], sample_rate: u32) -> Option<Vec<f32>> {
    if pcm_mono_i16.is_empty() || !(8_000..=48_000).contains(&sample_rate) {
        return None;
    }
    let resampled = resample_to_16khz(pcm_mono_i16, sample_rate);
    let start = resampled
        .len()
        .saturating_sub(SOURCE_SAMPLE_RATE as usize * MAX_ANALYSIS_SECONDS);
    let samples: Vec<f64> = resampled[start..]
        .iter()
        .map(|sample| f64::from(*sample) / 32_768.0)
        .collect();
    if samples.len() < 2 {
        return None;
    }
    let rms =
        (samples.iter().map(|value| value * value).sum::<f64>() / samples.len() as f64).sqrt();
    if !rms.is_finite() || rms <= 1e-7 {
        return None;
    }
    let peak = samples
        .iter()
        .fold(0.0f64, |seen, value| seen.max(value.abs()));
    let dc = samples.iter().sum::<f64>() / samples.len() as f64;
    let zero_crossings = samples
        .windows(2)
        .filter(|pair| pair[0].is_sign_positive() != pair[1].is_sign_positive())
        .count() as f64
        / (samples.len() - 1) as f64;
    let clipping =
        samples.iter().filter(|value| value.abs() >= 0.99).count() as f64 / samples.len() as f64;

    let frame_size = (SOURCE_SAMPLE_RATE as usize * 20) / 1_000;
    let mut frame_rms: Vec<f64> = samples
        .chunks(frame_size)
        .filter(|frame| frame.len() == frame_size)
        .map(|frame| {
            (frame.iter().map(|value| value * value).sum::<f64>() / frame.len() as f64).sqrt()
        })
        .collect();
    if frame_rms.is_empty() {
        frame_rms.push(rms);
    }
    frame_rms.sort_by(f64::total_cmp);
    let frame_mean = frame_rms.iter().sum::<f64>() / frame_rms.len() as f64;
    let frame_std = (frame_rms
        .iter()
        .map(|value| (value - frame_mean).powi(2))
        .sum::<f64>()
        / frame_rms.len() as f64)
        .sqrt();
    let percentile = |fraction: f64| {
        let index = ((frame_rms.len() - 1) as f64 * fraction).round() as usize;
        frame_rms[index]
    };

    let mut features = vec![
        (rms + 1e-9).ln(),
        peak / rms,
        zero_crossings,
        clipping,
        dc.abs(),
        (frame_mean + 1e-9).ln(),
        frame_std / (frame_mean + 1e-9),
        (percentile(0.9) + 1e-9).ln() - (percentile(0.1) + 1e-9).ln(),
    ];
    let denominator = (samples.len() - 1) as f64;
    let windowed: Vec<f64> = samples
        .iter()
        .enumerate()
        .map(|(index, sample)| {
            let window =
                0.5 - 0.5 * (2.0 * std::f64::consts::PI * index as f64 / denominator).cos();
            sample * window
        })
        .collect();
    for frequency in FREQUENCIES_HZ {
        let omega = 2.0 * std::f64::consts::PI * frequency / SOURCE_SAMPLE_RATE as f64;
        let coefficient = 2.0 * omega.cos();
        let mut previous = 0.0;
        let mut before_previous = 0.0;
        for sample in &windowed {
            let current = sample + coefficient * previous - before_previous;
            before_previous = previous;
            previous = current;
        }
        let power = previous * previous + before_previous * before_previous
            - coefficient * previous * before_previous;
        features.push((power.max(0.0) / samples.len() as f64 + 1e-12).ln());
    }
    let features: Vec<f32> = features.into_iter().map(|value| value as f32).collect();
    (features.len() == SOURCE_FEATURE_DIMENSIONS && finite_slice(&features)).then_some(features)
}

fn resample_to_16khz(input: &[i16], sample_rate: u32) -> Vec<i16> {
    if sample_rate == SOURCE_SAMPLE_RATE {
        return input.to_vec();
    }
    let output_length =
        ((input.len() as u64 * SOURCE_SAMPLE_RATE as u64).div_ceil(sample_rate as u64)) as usize;
    (0..output_length)
        .map(|index| {
            let position = index as f64 * sample_rate as f64 / SOURCE_SAMPLE_RATE as f64;
            let low = (position.floor() as usize).min(input.len() - 1);
            let high = (low + 1).min(input.len() - 1);
            let fraction = position - low as f64;
            (f64::from(input[low]) + f64::from(input[high] - input[low]) * fraction)
                .round()
                .clamp(f64::from(i16::MIN), f64::from(i16::MAX)) as i16
        })
        .collect()
}

fn finite_slice(values: &[f32]) -> bool {
    values.iter().all(|value| value.is_finite())
}

fn canonical_sha256(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|character| character.is_ascii_digit() || (b'a'..=b'f').contains(&character))
}

fn normalise(values: &[f32]) -> Option<Vec<f32>> {
    let norm = values
        .iter()
        .map(|value| f64::from(*value).powi(2))
        .sum::<f64>()
        .sqrt();
    if !norm.is_finite() || norm <= f64::EPSILON {
        return None;
    }
    Some(
        values
            .iter()
            .map(|value| (*value as f64 / norm) as f32)
            .collect(),
    )
}

fn is_unit(values: &[f32]) -> bool {
    let norm = values
        .iter()
        .map(|value| f64::from(*value).powi(2))
        .sum::<f64>()
        .sqrt();
    (norm - 1.0).abs() <= 1e-3
}

fn cosine(left: &[f32], right: &[f32]) -> f32 {
    if left.len() != right.len() {
        return 0.0;
    }
    left.iter()
        .zip(right)
        .map(|(left, right)| left * right)
        .sum::<f32>()
        .clamp(-1.0, 1.0)
}

const fn unknown() -> SourceObservation {
    SourceObservation {
        source: AudioSource::Unknown,
        confidence: 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn axis(index: usize) -> Vec<f32> {
        let mut vector = vec![0.0; SOURCE_FEATURE_DIMENSIONS];
        vector[index] = 1.0;
        vector
    }

    fn calibration() -> SourceCalibration {
        SourceCalibration {
            benchmark_receipt: format!("sha256:{}", "a".repeat(64)),
            feature_extractor: SOURCE_FEATURE_EXTRACTOR.into(),
            feature_mean: vec![0.0; SOURCE_FEATURE_DIMENSIONS],
            feature_scale: vec![1.0; SOURCE_FEATURE_DIMENSIONS],
            classes: REQUIRED_SOURCES
                .iter()
                .enumerate()
                .map(|(index, source)| SourceClassOperatingPoint {
                    source: *source,
                    centroid: axis(index),
                    minimum_similarity: 0.8,
                })
                .collect(),
            minimum_margin: 0.2,
            minimum_audio_ms: 100,
        }
    }

    #[test]
    fn reviewed_operating_point_classifies_and_ambiguity_fails_unknown() {
        let calibration = calibration();
        let mut live = axis(0);
        live[4] = 0.01;
        assert_eq!(
            calibration.classify_features(&live),
            SourceObservation {
                source: AudioSource::LiveRoom,
                confidence: 100,
            }
        );
        let mut ambiguous = vec![0.0; SOURCE_FEATURE_DIMENSIONS];
        ambiguous[0] = 1.0;
        ambiguous[1] = 1.0;
        assert_eq!(calibration.classify_features(&ambiguous), unknown());
    }

    #[test]
    fn calibration_rejects_guessed_or_incomplete_operating_points() {
        let mut value = calibration();
        value.minimum_margin = f32::NAN;
        assert!(value.validate().is_err());
        let mut value = calibration();
        value.classes.pop();
        assert!(value.validate().is_err());
        let mut value = calibration();
        value.classes[0].centroid[0] = 0.5;
        assert!(value.validate().is_err());
    }

    #[test]
    fn invariant_calibration_features_are_ignored_without_disabling_classification() {
        let mut calibration = calibration();
        calibration.feature_scale[8] = 0.0;
        let mut live = axis(0);
        live[8] = 99_999.0;
        assert!(calibration.validate().is_ok());
        assert_eq!(
            calibration.classify_features(&live),
            SourceObservation {
                source: AudioSource::LiveRoom,
                confidence: 100,
            }
        );

        calibration.feature_scale[8] = -1.0;
        assert!(calibration.validate().is_err());
    }

    #[test]
    fn receipt_requires_owner_review_and_exact_recording_set_binding() {
        let digest = "a".repeat(64);
        let mut receipt = ReviewedSourceCalibrationReceipt {
            schema_version: 1,
            suite_id: "eevee_voice_source_calibration".into(),
            status: "reviewed".into(),
            environment: SourceCalibrationEnvironment {
                name: "test room".into(),
                version: "v1".into(),
                stable: true,
                owner_consent: true,
            },
            recording_set_sha256: digest.clone(),
            acceptance_sha256: digest.clone(),
            derivation_sha256: digest.clone(),
            reviewed_at_unix_ms: 1,
            reviewed_by_owner: true,
            case_count: 8,
            required_sources: REQUIRED_SOURCES.to_vec(),
            calibration: calibration(),
        };
        assert!(receipt.clone().into_calibration().is_ok());
        receipt.reviewed_by_owner = false;
        assert!(receipt.into_calibration().is_err());
    }

    #[test]
    fn feature_extractor_is_bounded_resampled_and_silence_is_unknown() {
        let tone: Vec<i16> = (0..24_000)
            .map(|index| {
                (8_000.0 * (2.0 * std::f64::consts::PI * 440.0 * index as f64 / 24_000.0).sin())
                    as i16
            })
            .collect();
        let features = extract_source_features(&tone, 24_000).unwrap();
        assert_eq!(features.len(), SOURCE_FEATURE_DIMENSIONS);
        assert!(finite_slice(&features));
        assert!(extract_source_features(&vec![0; 16_000], 16_000).is_none());
    }

    #[test]
    fn feature_extractor_matches_the_calibration_tool_golden_vector() {
        let tone: Vec<i16> = (0..16_000)
            .map(|index| {
                (8_000.0 * (2.0 * std::f64::consts::PI * 440.0 * index as f64 / 16_000.0).sin())
                    as i16
            })
            .collect();
        let observed = extract_source_features(&tone, 16_000).unwrap();
        let expected = [
            -1.756_649_4,
            1.414_305_3,
            0.054_940_935,
            0.0,
            0.0,
            -1.756_668_1,
            0.006_112_897_3,
            0.016_267_773,
            -27.631_012,
            -27.630_869,
            -27.618_22,
            -27.613_344,
            -27.630_999,
            -20.279_264,
            -27.631_021,
            -27.631_021,
            -27.631_021,
            -19.695_555,
            -27.631_021,
            -27.631_021,
            -27.631_021,
            -27.631_021,
            -27.631_021,
            -24.888_863,
        ];
        for (actual, wanted) in observed.iter().zip(expected) {
            assert!((actual - wanted).abs() <= 1e-5, "{actual} != {wanted}");
        }
    }

    #[test]
    fn pcm_classification_uses_the_reviewed_trailing_window_exactly() {
        let tail: Vec<i16> = (0..1_600)
            .map(|index| {
                (8_000.0 * (2.0 * std::f64::consts::PI * 440.0 * index as f64 / 16_000.0).sin())
                    as i16
            })
            .collect();
        let tail_features = extract_source_features(&tail, 16_000).unwrap();
        let tail_unit = normalise(&tail_features).unwrap();
        let mut value = calibration();
        value.minimum_audio_ms = 100;
        value.classes[0].centroid = tail_unit.clone();
        value.classes[0].minimum_similarity = 0.999;
        for class in value.classes.iter_mut().skip(1) {
            class.centroid = tail_unit.iter().map(|entry| -*entry).collect();
            class.minimum_similarity = 0.999;
        }
        value.minimum_margin = 1.0;

        let mut longer = vec![i16::MAX; 16_000];
        longer.extend_from_slice(&tail);
        assert_eq!(
            value.classify_pcm(&tail, 16_000),
            value.classify_pcm(&longer, 16_000)
        );
        assert_eq!(
            value.classify_pcm(&longer, 16_000),
            SourceObservation {
                source: AudioSource::LiveRoom,
                confidence: 100,
            }
        );
        assert_eq!(value.classify_pcm(&tail[..1_599], 16_000), unknown());
    }
}
