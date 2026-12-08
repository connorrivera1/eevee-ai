//! Universal false-completion gate for capability execution.

use eevee_actions::GoalStatus;
use eevee_capabilities::{
    CapabilityExecutionId, CapabilityExecutionStatus, VerificationEnvironment,
    VerificationObservation, VerificationRecord, VerificationVerdict,
};

use crate::EeveeRuntime;

impl EeveeRuntime {
    pub fn record_capability_verification(
        &mut self,
        execution_id: &CapabilityExecutionId,
        observation: VerificationObservation,
        claimed_environment: VerificationEnvironment,
    ) -> Result<VerificationRecord, String> {
        let execution = self
            .core_registry
            .executions
            .get(execution_id)
            .cloned()
            .ok_or_else(|| format!("Unknown capability execution '{execution_id}'"))?;
        if observation.goal_id != execution.goal_id {
            return Err("Verification observation belongs to a different goal".into());
        }
        if !execution
            .composition
            .capability_ids()
            .contains(&observation.capability_id)
        {
            return Err("Verification observation names a capability outside the execution".into());
        }
        let capability = self
            .core_registry
            .capabilities
            .get(&observation.capability_id)
            .ok_or_else(|| "Verification capability is no longer registered".to_string())?;
        if !capability
            .definition
            .verification
            .verifier_ids
            .contains(&observation.verifier_id)
        {
            return Err("Verifier is not registered by the capability contract".into());
        }
        let record = observation.evaluate(
            capability.definition.verification.independent,
            claimed_environment,
        );
        let record_id = record.observation.record_id.clone();
        self.core_registry.verifications.record(record.clone())?;
        self.core_registry.executions.attach_verification(
            execution_id,
            record_id,
            record.observation.observed_at_unix_ms,
        )?;
        self.reconcile_capability_completion(execution_id, record.observation.observed_at_unix_ms)?;
        self.core_registry.refresh_updated_at();
        self.snapshot_revision = self.snapshot_revision.saturating_add(1);
        Ok(record)
    }

    pub fn reconcile_capability_completion(
        &mut self,
        execution_id: &CapabilityExecutionId,
        now_unix_ms: u64,
    ) -> Result<CapabilityExecutionStatus, String> {
        let execution = self
            .core_registry
            .executions
            .get(execution_id)
            .cloned()
            .ok_or_else(|| format!("Unknown capability execution '{execution_id}'"))?;
        let capabilities = execution.composition.capability_ids();
        let verified_capabilities = execution
            .verification_record_ids
            .iter()
            .filter_map(|id| self.core_registry.verifications.get(id))
            .filter(|record| record.verdict == VerificationVerdict::Verified)
            .map(|record| record.observation.capability_id.clone())
            .collect::<std::collections::BTreeSet<_>>();
        let has_uncertain = execution
            .verification_record_ids
            .iter()
            .filter_map(|id| self.core_registry.verifications.get(id))
            .any(|record| record.verdict == VerificationVerdict::Uncertain);
        let goal_status = self
            .goal_execution
            .goal(&eevee_actions::GoalId::new(execution.goal_id.clone())?)
            .map_err(|error| error.to_string())?
            .status;
        let status = if matches!(goal_status, GoalStatus::Cancelled) {
            CapabilityExecutionStatus::Cancelled
        } else if matches!(goal_status, GoalStatus::Failed) {
            CapabilityExecutionStatus::Failed
        } else if capabilities.is_subset(&verified_capabilities)
            && goal_status == GoalStatus::Completed
        {
            CapabilityExecutionStatus::Verified
        } else if has_uncertain {
            CapabilityExecutionStatus::Uncertain
        } else {
            CapabilityExecutionStatus::AwaitingVerification
        };
        self.core_registry
            .executions
            .update_status(execution_id, status, now_unix_ms)?;
        Ok(status)
    }

    pub fn mark_remote_effect_attempted(&mut self, idempotency_key: &str) -> Result<(), String> {
        self.core_registry
            .verifications
            .mark_remote_effect_consumed(idempotency_key)?;
        self.core_registry.refresh_updated_at();
        self.snapshot_revision = self.snapshot_revision.saturating_add(1);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eevee_capabilities::{CapabilityId, EvidenceAuthority, VerificationRecordId};

    #[test]
    fn worker_claim_cannot_become_verified_evidence() {
        let observation = VerificationObservation {
            record_id: VerificationRecordId::new("verify-worker-claim").unwrap(),
            goal_id: "goal-1".into(),
            capability_id: CapabilityId::new("project.inspect").unwrap(),
            criterion: "State was inspected".into(),
            expected: "ready".into(),
            observed: "ready".into(),
            authority: EvidenceAuthority::WorkerClaim,
            environment: VerificationEnvironment::Staging,
            verifier_id: "worker".into(),
            executor_id: "worker".into(),
            source_reference: "worker-summary".into(),
            observed_at_unix_ms: 1,
        };
        assert_eq!(
            observation
                .evaluate(true, VerificationEnvironment::Staging)
                .verdict,
            VerificationVerdict::Unverified
        );
    }

    #[test]
    fn uncertain_remote_effect_is_reconciled_instead_of_replayed() {
        let mut runtime = EeveeRuntime::start();
        runtime
            .mark_remote_effect_attempted("remote-publish-1")
            .unwrap();
        assert!(
            runtime
                .mark_remote_effect_attempted("remote-publish-1")
                .is_err()
        );
    }
}
