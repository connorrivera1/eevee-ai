//! Local microphone-source classification behind a reviewed operating point.
//!
//! The classifier uses the PCM already captured for speaker verification. It
//! opens no microphone, starts no model, and returns `Unknown` unless an
//! owner-only EEVEE-VOICE-BENCH calibration receipt is present and valid.

use std::fs::OpenOptions;
use std::io::Read;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use eevee_voice::awareness::AudioSource;
use eevee_voice::pipeline::SourceObservation;
use eevee_voice::source::{ReviewedSourceCalibrationReceipt, SourceCalibration};
use sha2::{Digest, Sha256};

const MAX_CALIBRATION_RECEIPT_BYTES: u64 = 2 * 1_024 * 1_024;

pub(crate) struct VoiceSourceState {
    calibration: Option<SourceCalibration>,
    calibration_receipt_sha256: Option<String>,
    issue: Option<String>,
}

impl Default for VoiceSourceState {
    fn default() -> Self {
        match calibration_path().and_then(|path| load_reviewed_calibration(&path)) {
            Ok(loaded) => Self {
                calibration: Some(loaded.calibration),
                calibration_receipt_sha256: Some(loaded.receipt_sha256),
                issue: None,
            },
            Err(issue) => Self {
                calibration: None,
                calibration_receipt_sha256: None,
                issue: Some(issue),
            },
        }
    }
}

impl VoiceSourceState {
    pub(crate) fn classify(&self, pcm_le16: &[u8], sample_rate: u32) -> SourceObservation {
        let Some(calibration) = &self.calibration else {
            return unknown();
        };
        let mut chunks = pcm_le16.chunks_exact(2);
        let samples: Vec<i16> = chunks
            .by_ref()
            .map(|bytes| i16::from_le_bytes([bytes[0], bytes[1]]))
            .collect();
        if !chunks.remainder().is_empty() {
            return unknown();
        }
        calibration.classify_pcm(&samples, sample_rate)
    }

    pub(crate) fn receipt_sha256(&self) -> Option<&str> {
        self.calibration_receipt_sha256.as_deref()
    }

    pub(crate) fn issue(&self) -> Option<&str> {
        self.issue.as_deref()
    }
}

struct LoadedCalibration {
    calibration: SourceCalibration,
    receipt_sha256: String,
}

fn calibration_path() -> Result<PathBuf, String> {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .ok_or_else(|| "reviewed voice source calibration is unavailable".to_string())?;
    Ok(home.join(
        "Library/Application Support/com.eevee.desktop/voice-source-calibration.reviewed.json",
    ))
}

fn load_reviewed_calibration(path: &Path) -> Result<LoadedCalibration, String> {
    let before = std::fs::symlink_metadata(path)
        .map_err(|_| "reviewed voice source calibration is unavailable".to_string())?;
    if before.file_type().is_symlink()
        || !before.file_type().is_file()
        || before.uid() != unsafe { libc::geteuid() }
        || before.nlink() != 1
        || before.mode() & 0o077 != 0
        || before.len() == 0
        || before.len() > MAX_CALIBRATION_RECEIPT_BYTES
    {
        return Err("reviewed voice source calibration file is not owner-safe".into());
    }
    let mut file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_CLOEXEC | libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .map_err(|_| "reviewed voice source calibration could not be opened safely".to_string())?;
    let opened = file
        .metadata()
        .map_err(|_| "reviewed voice source calibration metadata is unavailable".to_string())?;
    if opened.dev() != before.dev()
        || opened.ino() != before.ino()
        || opened.uid() != before.uid()
        || opened.nlink() != 1
        || opened.mode() & 0o077 != 0
        || opened.len() != before.len()
    {
        return Err("reviewed voice source calibration changed while opening".into());
    }
    let mut encoded = Vec::with_capacity(opened.len() as usize);
    file.by_ref()
        .take(MAX_CALIBRATION_RECEIPT_BYTES + 1)
        .read_to_end(&mut encoded)
        .map_err(|_| "reviewed voice source calibration could not be read".to_string())?;
    if encoded.len() as u64 > MAX_CALIBRATION_RECEIPT_BYTES {
        return Err("reviewed voice source calibration exceeds its size bound".into());
    }
    let receipt: ReviewedSourceCalibrationReceipt = serde_json::from_slice(&encoded)
        .map_err(|_| "reviewed voice source calibration receipt is malformed".to_string())?;
    let calibration = receipt.into_calibration().map_err(str::to_string)?;
    Ok(LoadedCalibration {
        calibration,
        receipt_sha256: format!("{:x}", Sha256::digest(&encoded)),
    })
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
    use eevee_voice::source::{
        SOURCE_FEATURE_DIMENSIONS, SOURCE_FEATURE_EXTRACTOR, SourceCalibrationEnvironment,
        SourceClassOperatingPoint,
    };
    use std::os::unix::fs::{PermissionsExt, symlink};

    fn axis(index: usize) -> Vec<f32> {
        let mut vector = vec![0.0; SOURCE_FEATURE_DIMENSIONS];
        vector[index] = 1.0;
        vector
    }

    fn receipt() -> ReviewedSourceCalibrationReceipt {
        let digest = "a".repeat(64);
        let sources = [
            AudioSource::LiveRoom,
            AudioSource::Television,
            AudioSource::VideoPlayback,
            AudioSource::Music,
        ];
        ReviewedSourceCalibrationReceipt {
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
            required_sources: sources.to_vec(),
            calibration: SourceCalibration {
                benchmark_receipt: format!("sha256:{digest}"),
                feature_extractor: SOURCE_FEATURE_EXTRACTOR.into(),
                feature_mean: vec![0.0; SOURCE_FEATURE_DIMENSIONS],
                feature_scale: vec![1.0; SOURCE_FEATURE_DIMENSIONS],
                classes: sources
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
            },
        }
    }

    fn write_receipt(path: &Path, receipt: &ReviewedSourceCalibrationReceipt) {
        std::fs::write(path, serde_json::to_vec(receipt).unwrap()).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).unwrap();
    }

    #[test]
    fn absent_calibration_is_explicitly_unknown() {
        let state = VoiceSourceState {
            calibration: None,
            calibration_receipt_sha256: None,
            issue: Some("not reviewed".into()),
        };
        assert_eq!(state.classify(&[0; 32_000], 16_000), unknown());
        assert_eq!(state.issue(), Some("not reviewed"));
    }

    #[test]
    fn owner_only_reviewed_receipt_loads_and_is_hash_bound() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("source.reviewed.json");
        write_receipt(&path, &receipt());
        let loaded = load_reviewed_calibration(&path).unwrap();
        assert_eq!(loaded.receipt_sha256.len(), 64);
        assert!(loaded.calibration.validate().is_ok());
    }

    #[test]
    fn permissive_linked_and_unreviewed_receipts_fail_closed() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("source.reviewed.json");
        write_receipt(&path, &receipt());
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(load_reviewed_calibration(&path).is_err());

        write_receipt(&path, &receipt());
        let link = directory.path().join("linked.json");
        symlink(&path, &link).unwrap();
        assert!(load_reviewed_calibration(&link).is_err());

        let mut unreviewed = receipt();
        unreviewed.reviewed_by_owner = false;
        write_receipt(&path, &unreviewed);
        assert!(load_reviewed_calibration(&path).is_err());
    }
}
