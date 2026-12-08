//! Core-owned lifecycle for persistent cognitive demands.
//!
//! Providers may perform an assigned attempt. They cannot create authority,
//! erase failed approaches, or satisfy their own demand.

use std::collections::BTreeSet;

use eevee_capabilities::{
    CognitiveAttemptOutcome, CognitiveDemand, CognitiveDemandId, DemandArtifact, DemandEvidence,
    FailureEntryId, VerificationRecordId, VerificationVerdict, WorkerTier,
};

use crate::EeveeRuntime;

impl EeveeRuntime {
    pub fn create_cognitive_demand(&mut self, demand: CognitiveDemand) -> Result<(), String> {
        let goal_id = eevee_actions::GoalId::new(demand.goal_id.clone())?;
        self.goal_execution
            .goal(&goal_id)
            .map_err(|error| error.to_string())?;
        self.apply_cognitive_demand_mutation(|ledger| ledger.record(demand))
    }

    pub fn assign_cognitive_demand(
        &mut self,
        demand_id: &CognitiveDemandId,
        tier: WorkerTier,
        worker_session_id: String,
        now_unix_ms: u64,
    ) -> Result<(), String> {
        self.apply_cognitive_demand_mutation(|ledger| {
            ledger.assign(demand_id, tier, worker_session_id, now_unix_ms)
        })
    }

    pub fn start_cognitive_attempt(
        &mut self,
        demand_id: &CognitiveDemandId,
        attempt_id: String,
        approach_fingerprint: String,
        now_unix_ms: u64,
    ) -> Result<(), String> {
        self.apply_cognitive_demand_mutation(|ledger| {
            ledger.start_attempt(demand_id, attempt_id, approach_fingerprint, now_unix_ms)
        })
    }

    pub fn finish_cognitive_attempt(
        &mut self,
        demand_id: &CognitiveDemandId,
        outcome: CognitiveAttemptOutcome,
        failure_id: Option<FailureEntryId>,
        evidence_references: BTreeSet<String>,
        now_unix_ms: u64,
    ) -> Result<(), String> {
        if let Some(failure_id) = &failure_id {
            let demand = self
                .core_registry
                .demands
                .get(demand_id)
                .ok_or_else(|| format!("Unknown cognitive demand '{demand_id}'"))?;
            let failure = self
                .core_registry
                .failures
                .entries()
                .iter()
                .find(|failure| &failure.id == failure_id)
                .ok_or_else(|| format!("Unknown cognitive failure '{failure_id}'"))?;
            if failure.goal_id != demand.goal_id {
                return Err("Cognitive attempt failure belongs to another goal".into());
            }
        }
        self.apply_cognitive_demand_mutation(|ledger| {
            ledger.finish_attempt(
                demand_id,
                outcome,
                failure_id,
                evidence_references,
                now_unix_ms,
            )
        })
    }

    pub fn escalate_cognitive_demand(
        &mut self,
        demand_id: &CognitiveDemandId,
        tier: WorkerTier,
        worker_session_id: String,
        now_unix_ms: u64,
    ) -> Result<(), String> {
        self.apply_cognitive_demand_mutation(|ledger| {
            ledger.escalate(demand_id, tier, worker_session_id, now_unix_ms)
        })
    }

    pub fn release_cognitive_worker(
        &mut self,
        demand_id: &CognitiveDemandId,
        now_unix_ms: u64,
    ) -> Result<(), String> {
        self.apply_cognitive_demand_mutation(|ledger| {
            ledger.release_assignment(demand_id, now_unix_ms)
        })
    }

    pub fn add_cognitive_evidence(
        &mut self,
        demand_id: &CognitiveDemandId,
        evidence: DemandEvidence,
        now_unix_ms: u64,
    ) -> Result<(), String> {
        self.apply_cognitive_demand_mutation(|ledger| {
            ledger.add_evidence(demand_id, evidence, now_unix_ms)
        })
    }

    pub fn add_cognitive_artifact(
        &mut self,
        demand_id: &CognitiveDemandId,
        artifact: DemandArtifact,
        now_unix_ms: u64,
    ) -> Result<(), String> {
        self.apply_cognitive_demand_mutation(|ledger| {
            ledger.add_artifact(demand_id, artifact, now_unix_ms)
        })
    }

    pub fn link_cognitive_thought(
        &mut self,
        demand_id: &CognitiveDemandId,
        thought_id: String,
        now_unix_ms: u64,
    ) -> Result<bool, String> {
        if self.domain_state.thoughts.get(&thought_id).is_none() {
            return Err(format!("Unknown persistent thought '{thought_id}'"));
        }
        self.apply_cognitive_demand_mutation(|ledger| {
            ledger.link_thought(demand_id, thought_id, now_unix_ms)
        })
    }

    pub fn satisfy_cognitive_demand(
        &mut self,
        demand_id: &CognitiveDemandId,
        verification_id: VerificationRecordId,
        now_unix_ms: u64,
    ) -> Result<(), String> {
        let verification = self
            .core_registry
            .verifications
            .get(&verification_id)
            .ok_or_else(|| format!("Unknown cognitive verification '{verification_id}'"))?;
        if verification.verdict != VerificationVerdict::Verified {
            return Err("A cognitive demand requires independently verified evidence".into());
        }
        self.apply_cognitive_demand_mutation(|ledger| {
            ledger.satisfy(demand_id, verification_id, now_unix_ms)
        })
    }

    fn apply_cognitive_demand_mutation<T>(
        &mut self,
        mutation: impl FnOnce(&mut eevee_capabilities::CognitiveDemandLedger) -> Result<T, String>,
    ) -> Result<T, String> {
        let before = self.core_registry.clone();
        let revision_before = self.snapshot_revision;
        match mutation(&mut self.core_registry.demands) {
            Ok(value) => {
                self.core_registry.refresh_updated_at();
                if let Err(error) = self.core_registry.validate() {
                    self.core_registry = before;
                    self.snapshot_revision = revision_before;
                    return Err(error);
                }
                self.snapshot_revision = self.snapshot_revision.saturating_add(1);
                Ok(value)
            }
            Err(error) => {
                self.core_registry = before;
                self.snapshot_revision = revision_before;
                Err(error)
            }
        }
    }
}
