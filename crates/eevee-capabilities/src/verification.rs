use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::{CapabilityId, VerificationRecordId, validate_identifier, validate_nonempty_bounded};

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum VerificationEnvironment {
    Simulated,
    Prototype,
    Staging,
    Production,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceAuthority {
    DirectObservation,
    AuthoritativeApi,
    ProviderReceipt,
    TestHarness,
    WorkerClaim,
    ModelClaim,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum VerificationVerdict {
    Verified,
    Unverified,
    Uncertain,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct VerificationObservation {
    pub record_id: VerificationRecordId,
    pub goal_id: String,
    pub capability_id: CapabilityId,
    pub criterion: String,
    pub expected: String,
    pub observed: String,
    pub authority: EvidenceAuthority,
    pub environment: VerificationEnvironment,
    pub verifier_id: String,
    pub executor_id: String,
    pub source_reference: String,
    pub observed_at_unix_ms: u64,
}

impl VerificationObservation {
    pub fn validate(&self) -> Result<(), String> {
        validate_identifier("Verification goal id", &self.goal_id)?;
        validate_identifier("Verifier id", &self.verifier_id)?;
        validate_identifier("Executor id", &self.executor_id)?;
        validate_nonempty_bounded("Verification criterion", &self.criterion, 2_000)?;
        validate_nonempty_bounded("Verification expected state", &self.expected, 8_192)?;
        validate_nonempty_bounded("Verification observed state", &self.observed, 8_192)?;
        validate_nonempty_bounded(
            "Verification source reference",
            &self.source_reference,
            4_096,
        )
    }

    pub fn evaluate(
        &self,
        independent_required: bool,
        claimed_environment: VerificationEnvironment,
    ) -> VerificationRecord {
        let invalid = self.validate().err();
        let (verdict, reason) = if let Some(error) = invalid {
            (VerificationVerdict::Unverified, error)
        } else if matches!(
            self.authority,
            EvidenceAuthority::ModelClaim | EvidenceAuthority::WorkerClaim
        ) {
            (
                VerificationVerdict::Unverified,
                "A model or worker claim is not independent completion evidence".into(),
            )
        } else if independent_required && self.verifier_id == self.executor_id {
            (
                VerificationVerdict::Unverified,
                "Independent verification cannot be performed by the executor".into(),
            )
        } else if environment_rank(self.environment) < environment_rank(claimed_environment) {
            (
                VerificationVerdict::Uncertain,
                "Evidence from a lower environment cannot promote the claimed environment".into(),
            )
        } else if self.observed != self.expected {
            (
                VerificationVerdict::Unverified,
                "Observed state does not match the required state".into(),
            )
        } else {
            (
                VerificationVerdict::Verified,
                "Independent authoritative evidence matches the required state".into(),
            )
        };
        VerificationRecord {
            observation: self.clone(),
            verdict,
            reason,
        }
    }
}

fn environment_rank(environment: VerificationEnvironment) -> u8 {
    match environment {
        VerificationEnvironment::Simulated => 0,
        VerificationEnvironment::Prototype => 1,
        VerificationEnvironment::Staging => 2,
        VerificationEnvironment::Production => 3,
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct VerificationRecord {
    pub observation: VerificationObservation,
    pub verdict: VerificationVerdict,
    pub reason: String,
}

impl VerificationRecord {
    pub fn validate(&self) -> Result<(), String> {
        self.observation.validate()?;
        validate_nonempty_bounded("Verification reason", &self.reason, 2_000)
    }
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct VerificationLedger {
    records: BTreeMap<VerificationRecordId, VerificationRecord>,
    consumed_remote_effects: BTreeSet<String>,
    updated_at_unix_ms: u64,
}

impl VerificationLedger {
    pub fn record(&mut self, record: VerificationRecord) -> Result<(), String> {
        record.validate()?;
        let id = record.observation.record_id.clone();
        if self.records.contains_key(&id) {
            return Err(format!("Verification record '{id}' already exists"));
        }
        self.updated_at_unix_ms = self
            .updated_at_unix_ms
            .max(record.observation.observed_at_unix_ms);
        self.records.insert(id, record);
        Ok(())
    }

    pub fn get(&self, id: &VerificationRecordId) -> Option<&VerificationRecord> {
        self.records.get(id)
    }

    pub fn mark_remote_effect_consumed(&mut self, idempotency_key: &str) -> Result<(), String> {
        validate_identifier("Remote effect idempotency key", idempotency_key)?;
        if !self.consumed_remote_effects.insert(idempotency_key.into()) {
            return Err(
                "Remote effect was already attempted and must be reconciled, not replayed".into(),
            );
        }
        Ok(())
    }

    pub fn can_complete(&self, ids: &[VerificationRecordId]) -> bool {
        !ids.is_empty()
            && ids.iter().all(|id| {
                self.records
                    .get(id)
                    .is_some_and(|record| record.verdict == VerificationVerdict::Verified)
            })
    }

    pub fn updated_at_unix_ms(&self) -> u64 {
        self.updated_at_unix_ms
    }

    pub fn validate(&self) -> Result<(), String> {
        for (id, record) in &self.records {
            if id != &record.observation.record_id {
                return Err("Verification ledger key does not match record".into());
            }
            record.validate()?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn observation(authority: EvidenceAuthority) -> VerificationObservation {
        VerificationObservation {
            record_id: VerificationRecordId::new("verification-1").unwrap(),
            goal_id: "goal-1".into(),
            capability_id: CapabilityId::new("project.deploy").unwrap(),
            criterion: "Deployment is healthy".into(),
            expected: "ready".into(),
            observed: "ready".into(),
            authority,
            environment: VerificationEnvironment::Staging,
            verifier_id: "health-probe".into(),
            executor_id: "deployment-worker".into(),
            source_reference: "receipt-1".into(),
            observed_at_unix_ms: 10,
        }
    }

    #[test]
    fn model_claims_and_same_actor_checks_never_clear_completion() {
        assert_eq!(
            observation(EvidenceAuthority::ModelClaim)
                .evaluate(true, VerificationEnvironment::Staging)
                .verdict,
            VerificationVerdict::Unverified
        );
        let mut same_actor = observation(EvidenceAuthority::DirectObservation);
        same_actor.verifier_id = same_actor.executor_id.clone();
        assert_eq!(
            same_actor
                .evaluate(true, VerificationEnvironment::Staging)
                .verdict,
            VerificationVerdict::Unverified
        );
    }

    #[test]
    fn staging_evidence_cannot_be_called_production_verified() {
        assert_eq!(
            observation(EvidenceAuthority::AuthoritativeApi)
                .evaluate(true, VerificationEnvironment::Production)
                .verdict,
            VerificationVerdict::Uncertain
        );
    }

    #[test]
    fn remote_side_effects_are_never_replayed_after_an_uncertain_result() {
        let mut ledger = VerificationLedger::default();
        ledger.mark_remote_effect_consumed("publish-1").unwrap();
        assert!(ledger.mark_remote_effect_consumed("publish-1").is_err());
    }
}
