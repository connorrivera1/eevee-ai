//! Privacy-bounded ambient context retention.
//!
//! The rolling buffer keeps typed local representations with provenance. Raw
//! audio can be referenced only by an ephemeral handle and can never be
//! promoted into durable memory through this API.

use std::collections::VecDeque;

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ProvenanceKind {
    LocalTranscript,
    AudioClassification,
    SpeakerEstimate,
    ModelInterpretation,
    ComputerContext,
    UserStatement,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TruthStatus {
    Observed,
    TranscribedStatement,
    ClassifierEstimate,
    ModelInference,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ConsentStatus {
    ConnorOnly,
    OtherPeopleConsented,
    OtherPeopleConsentUnknown,
    LegalHoldAuthorized,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case", tag = "kind", content = "value")]
pub enum ContextRepresentation {
    Transcript(String),
    AcousticFeatures(String),
    SpeakerEstimate(String),
    TopicSummary(String),
    TaskContext(String),
    Decision(String),
    Commitment(String),
    ModelInterpretation(String),
    /// A pointer into an encrypted temporary audio store, never the bytes.
    EphemeralRawAudioHandle(String),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RetentionClass {
    Rolling,
    EmergencyHold,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub struct ContextProvenance {
    pub capture_id: String,
    pub source: String,
    /// Confidence attached by the local source classifier. Keeping it beside
    /// the source label prevents a weak/unknown acoustic verdict from being
    /// laundered into trusted room context merely because the transcript was
    /// retained locally.
    #[serde(default)]
    pub source_confidence: u8,
    pub kind: ProvenanceKind,
    pub truth_status: TruthStatus,
    pub observed_at_ms: u64,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub struct ContextRecord {
    pub id: String,
    pub representation: ContextRepresentation,
    pub provenance: ContextProvenance,
    pub consent: ConsentStatus,
    pub retention: RetentionClass,
    pub expires_at_ms: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PromotionReason {
    ConnorExplicitlyReferenced,
    ImportantCommitment,
    ProjectDecision,
    RelevantOngoingTask,
    SignificantEvent,
    EmergencyContext,
    ClearlyMemoryWorthy,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub struct DurableMemoryCandidate {
    pub source_record_id: String,
    pub representation: ContextRepresentation,
    pub provenance: ContextProvenance,
    pub promotion_reason: PromotionReason,
    pub consent: ConsentStatus,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RetentionError {
    InvalidConfiguration,
    InvalidRecord,
    NotFound,
    Expired,
    RawAudioCannotBeDurable,
    OtherPeopleConsentUnresolved,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub struct ContextBufferConfig {
    pub max_records: usize,
    pub rolling_ttl_ms: u64,
    pub emergency_hold_ttl_ms: u64,
}

impl ContextBufferConfig {
    pub const fn new(
        max_records: usize,
        rolling_ttl_ms: u64,
        emergency_hold_ttl_ms: u64,
    ) -> Result<Self, RetentionError> {
        if max_records == 0
            || rolling_ttl_ms == 0
            || emergency_hold_ttl_ms == 0
            || emergency_hold_ttl_ms < rolling_ttl_ms
        {
            return Err(RetentionError::InvalidConfiguration);
        }
        Ok(Self {
            max_records,
            rolling_ttl_ms,
            emergency_hold_ttl_ms,
        })
    }
}

#[derive(Clone, Debug)]
pub struct ContextBuffer {
    config: ContextBufferConfig,
    records: VecDeque<ContextRecord>,
}

impl ContextBuffer {
    pub fn new(config: ContextBufferConfig) -> Self {
        Self {
            config,
            records: VecDeque::with_capacity(config.max_records),
        }
    }

    pub fn push(&mut self, mut record: ContextRecord, now_ms: u64) -> Result<(), RetentionError> {
        if record.id.trim().is_empty()
            || record.provenance.capture_id.trim().is_empty()
            || record.provenance.source.trim().is_empty()
            || record.provenance.source_confidence > 100
            || record.provenance.observed_at_ms > now_ms
        {
            return Err(RetentionError::InvalidRecord);
        }
        self.expire(now_ms);
        self.records.retain(|existing| existing.id != record.id);
        let ttl = match record.retention {
            RetentionClass::Rolling => self.config.rolling_ttl_ms,
            RetentionClass::EmergencyHold => self.config.emergency_hold_ttl_ms,
        };
        // The caller cannot smuggle a longer retention period into the record.
        record.expires_at_ms = record.provenance.observed_at_ms.saturating_add(ttl);
        if record.expires_at_ms <= now_ms {
            return Err(RetentionError::Expired);
        }
        while self.records.len() >= self.config.max_records {
            self.records.pop_front();
        }
        self.records.push_back(record);
        Ok(())
    }

    pub fn expire(&mut self, now_ms: u64) -> usize {
        let before = self.records.len();
        self.records.retain(|record| record.expires_at_ms > now_ms);
        before.saturating_sub(self.records.len())
    }

    /// Remove ordinary context involving other people when consent expires or
    /// is withdrawn. A separately authorized legal hold is not silently
    /// destroyed by this ordinary consent control.
    pub fn discard_other_people_context(&mut self) -> usize {
        let before = self.records.len();
        self.records.retain(|record| {
            matches!(
                record.consent,
                ConsentStatus::ConnorOnly | ConsentStatus::LegalHoldAuthorized
            )
        });
        before.saturating_sub(self.records.len())
    }

    /// Release emergency retention as soon as the event no longer needs it.
    /// Records return to the ordinary rolling deadline; already-old records are
    /// removed immediately.
    pub fn release_emergency_hold(&mut self, now_ms: u64) {
        for record in &mut self.records {
            if record.retention == RetentionClass::EmergencyHold {
                record.retention = RetentionClass::Rolling;
                record.expires_at_ms = record
                    .provenance
                    .observed_at_ms
                    .saturating_add(self.config.rolling_ttl_ms);
            }
        }
        self.expire(now_ms);
    }

    pub fn records(&self) -> impl Iterator<Item = &ContextRecord> {
        self.records.iter()
    }

    pub fn len(&self) -> usize {
        self.records.len()
    }

    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }

    pub fn promotion_candidate(
        &self,
        record_id: &str,
        reason: PromotionReason,
        now_ms: u64,
    ) -> Result<DurableMemoryCandidate, RetentionError> {
        let record = self
            .records
            .iter()
            .find(|record| record.id == record_id)
            .ok_or(RetentionError::NotFound)?;
        if record.expires_at_ms <= now_ms {
            return Err(RetentionError::Expired);
        }
        if matches!(
            record.representation,
            ContextRepresentation::EphemeralRawAudioHandle(_)
        ) {
            return Err(RetentionError::RawAudioCannotBeDurable);
        }
        if record.consent == ConsentStatus::OtherPeopleConsentUnknown {
            return Err(RetentionError::OtherPeopleConsentUnresolved);
        }
        Ok(DurableMemoryCandidate {
            source_record_id: record.id.clone(),
            representation: record.representation.clone(),
            provenance: record.provenance.clone(),
            promotion_reason: reason,
            consent: record.consent,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> ContextBufferConfig {
        ContextBufferConfig::new(3, 1_000, 5_000).unwrap()
    }

    fn record(id: &str, at: u64, representation: ContextRepresentation) -> ContextRecord {
        ContextRecord {
            id: id.into(),
            representation,
            provenance: ContextProvenance {
                capture_id: format!("capture-{id}"),
                source: "local_microphone".into(),
                source_confidence: 100,
                kind: ProvenanceKind::LocalTranscript,
                truth_status: TruthStatus::TranscribedStatement,
                observed_at_ms: at,
            },
            consent: ConsentStatus::ConnorOnly,
            retention: RetentionClass::Rolling,
            expires_at_ms: u64::MAX,
        }
    }

    #[test]
    fn rolling_context_ages_out() {
        let mut buffer = ContextBuffer::new(config());
        buffer
            .push(
                record(
                    "one",
                    100,
                    ContextRepresentation::Transcript("hello".into()),
                ),
                100,
            )
            .unwrap();
        assert_eq!(buffer.expire(1_100), 1);
        assert!(buffer.is_empty());
    }

    #[test]
    fn caller_cannot_extend_retention_with_a_forged_deadline() {
        let mut buffer = ContextBuffer::new(config());
        let mut entry = record(
            "one",
            100,
            ContextRepresentation::TopicSummary("migration".into()),
        );
        entry.expires_at_ms = u64::MAX;
        buffer.push(entry, 100).unwrap();
        assert_eq!(buffer.records().next().unwrap().expires_at_ms, 1_100);
    }

    #[test]
    fn capacity_is_bounded_and_keeps_the_recent_context() {
        let mut buffer = ContextBuffer::new(config());
        for (id, at) in [("one", 100), ("two", 200), ("three", 300), ("four", 400)] {
            buffer
                .push(
                    record(id, at, ContextRepresentation::TopicSummary(id.into())),
                    at,
                )
                .unwrap();
        }
        assert_eq!(buffer.len(), 3);
        assert_eq!(buffer.records().next().unwrap().id, "two");
    }

    #[test]
    fn raw_audio_can_never_be_promoted() {
        let mut buffer = ContextBuffer::new(config());
        buffer
            .push(
                record(
                    "audio",
                    100,
                    ContextRepresentation::EphemeralRawAudioHandle("encrypted-temp-7".into()),
                ),
                100,
            )
            .unwrap();
        assert_eq!(
            buffer.promotion_candidate("audio", PromotionReason::ConnorExplicitlyReferenced, 200,),
            Err(RetentionError::RawAudioCannotBeDurable)
        );
    }

    #[test]
    fn other_people_require_resolved_consent_before_durable_memory() {
        let mut buffer = ContextBuffer::new(config());
        let mut entry = record(
            "other",
            100,
            ContextRepresentation::Transcript("another person said something".into()),
        );
        entry.consent = ConsentStatus::OtherPeopleConsentUnknown;
        buffer.push(entry, 100).unwrap();
        assert_eq!(
            buffer.promotion_candidate("other", PromotionReason::ProjectDecision, 200),
            Err(RetentionError::OtherPeopleConsentUnresolved)
        );
    }

    #[test]
    fn withdrawing_consent_discards_other_people_context_only() {
        let mut buffer = ContextBuffer::new(config());
        let mut consented = record(
            "consented",
            100,
            ContextRepresentation::Transcript("another person spoke".into()),
        );
        consented.consent = ConsentStatus::OtherPeopleConsented;
        buffer.push(consented, 100).unwrap();
        let mut unknown = record(
            "unknown",
            101,
            ContextRepresentation::Transcript("speaker was uncertain".into()),
        );
        unknown.consent = ConsentStatus::OtherPeopleConsentUnknown;
        buffer.push(unknown, 101).unwrap();
        buffer
            .push(
                record(
                    "connor",
                    102,
                    ContextRepresentation::Transcript("Connor spoke".into()),
                ),
                102,
            )
            .unwrap();

        assert_eq!(buffer.discard_other_people_context(), 2);
        assert_eq!(buffer.len(), 1);
        assert_eq!(buffer.records().next().unwrap().id, "connor");
    }

    #[test]
    fn promoted_context_keeps_provenance_and_inference_status() {
        let mut buffer = ContextBuffer::new(config());
        let mut entry = record(
            "interpretation",
            100,
            ContextRepresentation::ModelInterpretation("they may be worried".into()),
        );
        entry.provenance.kind = ProvenanceKind::ModelInterpretation;
        entry.provenance.truth_status = TruthStatus::ModelInference;
        buffer.push(entry, 100).unwrap();
        let candidate = buffer
            .promotion_candidate("interpretation", PromotionReason::RelevantOngoingTask, 200)
            .unwrap();
        assert_eq!(
            candidate.provenance.truth_status,
            TruthStatus::ModelInference
        );
    }

    #[test]
    fn emergency_hold_is_bounded_and_releasable() {
        let mut buffer = ContextBuffer::new(config());
        let mut entry = record(
            "emergency",
            100,
            ContextRepresentation::AcousticFeatures("impact classifier 0.92".into()),
        );
        entry.retention = RetentionClass::EmergencyHold;
        buffer.push(entry, 100).unwrap();
        assert_eq!(buffer.records().next().unwrap().expires_at_ms, 5_100);
        buffer.release_emergency_hold(1_500);
        assert!(buffer.is_empty());
    }

    #[test]
    fn invalid_buffer_configuration_is_rejected() {
        assert_eq!(
            ContextBufferConfig::new(0, 1, 2),
            Err(RetentionError::InvalidConfiguration)
        );
        assert_eq!(
            ContextBufferConfig::new(1, 10, 5),
            Err(RetentionError::InvalidConfiguration)
        );
    }
}
