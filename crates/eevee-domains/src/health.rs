use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct HealthObservation {
    pub id: String,
    pub recording_reference: String,
    pub segment_start_ms: u64,
    pub segment_end_ms: u64,
    pub observation: String,
    pub source_receipt: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct HealthInterpretation {
    pub id: String,
    pub observation_ids: BTreeSet<String>,
    pub possible_interpretation: String,
    pub confidence_milli: u16,
    pub limitations: Vec<String>,
    pub recommended_next_step: String,
    pub authoritative_reference_ids: BTreeSet<String>,
    pub explicitly_non_diagnostic: bool,
}

impl HealthInterpretation {
    pub fn validate(
        &self,
        observations: &BTreeMap<String, HealthObservation>,
    ) -> Result<(), String> {
        validate_id(&self.id)?;
        if self.observation_ids.is_empty()
            || self
                .observation_ids
                .iter()
                .any(|id| !observations.contains_key(id))
        {
            return Err("Health interpretation requires known observations".into());
        }
        if self.possible_interpretation.trim().is_empty()
            || self.confidence_milli > 1_000
            || self.limitations.is_empty()
            || self.recommended_next_step.trim().is_empty()
            || self.authoritative_reference_ids.is_empty()
            || !self.explicitly_non_diagnostic
        {
            return Err(
                "Health interpretation requires confidence, limitations, references, next step, and non-diagnostic boundary"
                    .into(),
            );
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum HealthReviewStatus {
    AwaitingData,
    Reviewing,
    AwaitingSpecialist,
    FindingsReady,
    ProfessionalEvaluationRecommended,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct HealthReview {
    pub id: String,
    pub recording_reference: String,
    pub status: HealthReviewStatus,
    #[serde(default)]
    pub observations: BTreeMap<String, HealthObservation>,
    #[serde(default)]
    pub interpretations: BTreeMap<String, HealthInterpretation>,
    #[serde(default)]
    pub selected_segment_ids: BTreeSet<String>,
    pub specialist_execution_id: Option<String>,
    pub independent_verification_id: Option<String>,
    pub emergency_action_authorized: bool,
    pub updated_at_unix_ms: u64,
}

impl HealthReview {
    pub fn validate(&self) -> Result<(), String> {
        validate_id(&self.id)?;
        if self.recording_reference.trim().is_empty() {
            return Err("Health review requires a recording reference".into());
        }
        if self.emergency_action_authorized {
            return Err("Health review cannot authorize emergency actions".into());
        }
        for interpretation in self.interpretations.values() {
            interpretation.validate(&self.observations)?;
        }
        if self.status == HealthReviewStatus::FindingsReady
            && (self.specialist_execution_id.is_none()
                || self.independent_verification_id.is_none()
                || self.interpretations.is_empty())
        {
            return Err(
                "Ready health findings require specialist work and independent verification".into(),
            );
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct HealthWorkspace {
    #[serde(default)]
    pub reviews: BTreeMap<String, HealthReview>,
    pub selected_review_id: Option<String>,
    pub updated_at_unix_ms: u64,
}

impl HealthWorkspace {
    pub fn validate(&self) -> Result<(), String> {
        for review in self.reviews.values() {
            review.validate()?;
        }
        Ok(())
    }
}

fn validate_id(value: &str) -> Result<(), String> {
    if value.is_empty()
        || value.len() > 180
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_' | b':'))
    {
        return Err("Health id must be a 1-180 character identifier".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn high_stakes_review_cannot_turn_possible_interpretation_into_diagnosis() {
        let observations = BTreeMap::from([(
            "segment-1".into(),
            HealthObservation {
                id: "segment-1".into(),
                recording_reference: "ecg-1".into(),
                segment_start_ms: 18_000,
                segment_end_ms: 21_000,
                observation: "Irregular spacing is visible".into(),
                source_receipt: "provider:ecg-1".into(),
            },
        )]);
        let unsafe_interpretation = HealthInterpretation {
            id: "finding-1".into(),
            observation_ids: BTreeSet::from(["segment-1".into()]),
            possible_interpretation: "This could be consistent with an irregular rhythm".into(),
            confidence_milli: 600,
            limitations: vec!["Single-lead recording".into()],
            recommended_next_step: "Ask a qualified clinician to review it".into(),
            authoritative_reference_ids: BTreeSet::from(["medical-reference-1".into()]),
            explicitly_non_diagnostic: false,
        };
        assert!(unsafe_interpretation.validate(&observations).is_err());
    }
}
