use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::{
    AuthorizationEnvelopeId, CapabilityExecutionId, CognitiveDemandId, FailureEntryId, ProjectId,
    VerificationRecordId, WorkerTier, WorkspaceId, validate_identifier, validate_nonempty_bounded,
};

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CognitiveNeed {
    UnderstandUnfamiliarScreen,
    ResearchCurrentRequirements,
    ResolveArchitectureConflict,
    InvestigateAnomaly,
    ModifyRepository,
    ExplainResult,
    OperateComputer,
    GeneralReasoning,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CognitiveDemandStatus {
    Open,
    Assigned,
    Running,
    AwaitingVerification,
    Satisfied,
    Blocked,
    Cancelled,
}

impl CognitiveDemandStatus {
    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Satisfied | Self::Cancelled)
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CognitiveAttemptOutcome {
    Running,
    Insufficient,
    Failed,
    Completed,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DemandEvidence {
    pub reference: String,
    pub summary: String,
    pub observed_at_unix_ms: u64,
}

impl DemandEvidence {
    fn validate(&self) -> Result<(), String> {
        validate_nonempty_bounded("Demand evidence reference", &self.reference, 1_024)?;
        validate_nonempty_bounded("Demand evidence summary", &self.summary, 2_000)
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DemandArtifact {
    pub id: String,
    pub kind: String,
    pub reference: String,
    pub digest: Option<String>,
    pub created_at_unix_ms: u64,
}

impl DemandArtifact {
    fn validate(&self) -> Result<(), String> {
        validate_identifier("Demand artifact id", &self.id)?;
        validate_identifier("Demand artifact kind", &self.kind)?;
        validate_nonempty_bounded("Demand artifact reference", &self.reference, 2_000)?;
        if let Some(digest) = &self.digest {
            validate_nonempty_bounded("Demand artifact digest", digest, 256)?;
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CognitiveAttempt {
    pub id: String,
    pub tier: WorkerTier,
    pub worker_session_id: String,
    pub approach_fingerprint: String,
    pub outcome: CognitiveAttemptOutcome,
    pub failure_id: Option<FailureEntryId>,
    #[serde(default)]
    pub evidence_references: BTreeSet<String>,
    pub started_at_unix_ms: u64,
    pub completed_at_unix_ms: Option<u64>,
}

impl CognitiveAttempt {
    fn validate(&self) -> Result<(), String> {
        validate_identifier("Cognitive attempt id", &self.id)?;
        if self.tier < WorkerTier::Local {
            return Err("A cognitive attempt requires a real worker tier".into());
        }
        validate_identifier("Cognitive worker session id", &self.worker_session_id)?;
        validate_nonempty_bounded(
            "Cognitive attempt approach fingerprint",
            &self.approach_fingerprint,
            4_000,
        )?;
        for reference in &self.evidence_references {
            validate_nonempty_bounded("Cognitive attempt evidence reference", reference, 1_024)?;
        }
        match self.outcome {
            CognitiveAttemptOutcome::Running => {
                if self.completed_at_unix_ms.is_some() || self.failure_id.is_some() {
                    return Err("A running cognitive attempt cannot have a result".into());
                }
            }
            CognitiveAttemptOutcome::Insufficient | CognitiveAttemptOutcome::Failed => {
                if self.completed_at_unix_ms.is_none() || self.failure_id.is_none() {
                    return Err(
                        "An insufficient or failed cognitive attempt requires completion and a failure journal reference"
                            .into(),
                    );
                }
            }
            CognitiveAttemptOutcome::Completed => {
                if self.completed_at_unix_ms.is_none()
                    || self.failure_id.is_some()
                    || self.evidence_references.is_empty()
                {
                    return Err(
                        "A completed cognitive attempt requires evidence and no failure reference"
                            .into(),
                    );
                }
            }
        }
        if self
            .completed_at_unix_ms
            .is_some_and(|completed| completed < self.started_at_unix_ms)
        {
            return Err("Cognitive attempt completion predates its start".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CognitiveDemand {
    pub id: CognitiveDemandId,
    pub goal_id: String,
    pub execution_id: Option<CapabilityExecutionId>,
    pub workspace_id: Option<WorkspaceId>,
    pub project_id: Option<ProjectId>,
    pub need: CognitiveNeed,
    pub objective: String,
    pub success_criteria: Vec<String>,
    #[serde(default)]
    pub known_evidence: Vec<DemandEvidence>,
    #[serde(default)]
    pub thought_ids: BTreeSet<String>,
    #[serde(default)]
    pub artifacts: Vec<DemandArtifact>,
    pub authorization_id: AuthorizationEnvelopeId,
    pub minimum_tier: WorkerTier,
    pub preferred_tier: WorkerTier,
    pub assigned_tier: Option<WorkerTier>,
    pub assigned_worker_session_id: Option<String>,
    pub status: CognitiveDemandStatus,
    #[serde(default)]
    pub attempts: Vec<CognitiveAttempt>,
    pub blocker: Option<String>,
    pub verification_id: Option<VerificationRecordId>,
    pub created_at_unix_ms: u64,
    pub updated_at_unix_ms: u64,
}

impl CognitiveDemand {
    pub fn validate(&self) -> Result<(), String> {
        validate_identifier("Cognitive demand id", self.id.as_str())?;
        validate_identifier("Cognitive demand goal id", &self.goal_id)?;
        validate_nonempty_bounded("Cognitive demand objective", &self.objective, 8_000)?;
        if self.success_criteria.is_empty() || self.success_criteria.len() > 32 {
            return Err("Cognitive demand requires 1-32 success criteria".into());
        }
        let mut criteria = BTreeSet::new();
        for criterion in &self.success_criteria {
            validate_nonempty_bounded("Cognitive demand success criterion", criterion, 2_000)?;
            if !criteria.insert(criterion) {
                return Err("Cognitive demand success criteria must be unique".into());
            }
        }
        if self.project_id.is_some() && self.workspace_id.is_none() {
            return Err("A project-bound cognitive demand requires its workspace".into());
        }
        if self.minimum_tier < WorkerTier::Local || self.preferred_tier < self.minimum_tier {
            return Err("Cognitive demand worker bounds are invalid".into());
        }
        if self.updated_at_unix_ms < self.created_at_unix_ms {
            return Err("Cognitive demand update predates creation".into());
        }
        if self.known_evidence.len() > 128
            || self.thought_ids.len() > 64
            || self.artifacts.len() > 128
            || self.attempts.len() > 32
        {
            return Err("Cognitive demand retained state exceeds its bound".into());
        }
        let mut evidence = BTreeSet::new();
        for item in &self.known_evidence {
            item.validate()?;
            if !evidence.insert(item.reference.as_str()) {
                return Err("Cognitive demand evidence references must be unique".into());
            }
        }
        for thought_id in &self.thought_ids {
            validate_identifier("Cognitive demand thought id", thought_id)?;
        }
        let mut artifacts = BTreeSet::new();
        for artifact in &self.artifacts {
            artifact.validate()?;
            if !artifacts.insert(artifact.id.as_str()) {
                return Err("Cognitive demand artifact ids must be unique".into());
            }
        }
        let mut attempts = BTreeSet::new();
        let mut running_attempts = 0;
        for attempt in &self.attempts {
            attempt.validate()?;
            if !attempts.insert(attempt.id.as_str()) {
                return Err("Cognitive demand attempt ids must be unique".into());
            }
            if attempt.tier < self.minimum_tier {
                return Err("Cognitive attempt is below the demand's minimum tier".into());
            }
            if attempt.outcome == CognitiveAttemptOutcome::Running {
                running_attempts += 1;
            }
        }
        if running_attempts > 1 {
            return Err("A cognitive demand can have only one running attempt".into());
        }
        match self.status {
            CognitiveDemandStatus::Open | CognitiveDemandStatus::Cancelled => {
                if self.assigned_tier.is_some()
                    || self.assigned_worker_session_id.is_some()
                    || running_attempts > 0
                {
                    return Err("An open or cancelled demand cannot retain an assignment".into());
                }
            }
            CognitiveDemandStatus::Assigned => {
                self.validate_assignment()?;
                if running_attempts > 0 {
                    return Err("An assigned demand cannot already have a running attempt".into());
                }
            }
            CognitiveDemandStatus::Running => {
                self.validate_assignment()?;
                if running_attempts != 1 {
                    return Err("A running demand requires exactly one running attempt".into());
                }
            }
            CognitiveDemandStatus::AwaitingVerification | CognitiveDemandStatus::Satisfied => {
                self.validate_assignment()?;
                if running_attempts > 0
                    || !self.attempts.last().is_some_and(|attempt| {
                        attempt.outcome == CognitiveAttemptOutcome::Completed
                    })
                {
                    return Err(
                        "A demand awaiting or passing verification requires a completed attempt"
                            .into(),
                    );
                }
            }
            CognitiveDemandStatus::Blocked => {
                if self.blocker.is_none() || running_attempts > 0 {
                    return Err("A blocked demand requires a blocker and no running attempt".into());
                }
            }
        }
        if let Some(blocker) = &self.blocker {
            validate_nonempty_bounded("Cognitive demand blocker", blocker, 2_000)?;
            if self.status != CognitiveDemandStatus::Blocked {
                return Err("Only a blocked demand can retain a blocker".into());
            }
        }
        if self.status == CognitiveDemandStatus::Satisfied {
            if self.verification_id.is_none() {
                return Err("A satisfied demand requires independent verification".into());
            }
        } else if self.verification_id.is_some() {
            return Err("Only a satisfied demand can retain completion verification".into());
        }
        Ok(())
    }

    fn validate_assignment(&self) -> Result<(), String> {
        let tier = self
            .assigned_tier
            .ok_or_else(|| "Assigned cognitive demand has no worker tier".to_string())?;
        if tier < self.minimum_tier {
            return Err("Assigned worker is below the cognitive demand minimum".into());
        }
        validate_identifier(
            "Assigned cognitive worker session id",
            self.assigned_worker_session_id
                .as_deref()
                .ok_or_else(|| "Assigned cognitive demand has no worker session".to_string())?,
        )
    }
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CognitiveDemandLedger {
    records: BTreeMap<CognitiveDemandId, CognitiveDemand>,
    updated_at_unix_ms: u64,
}

impl CognitiveDemandLedger {
    pub fn record(&mut self, demand: CognitiveDemand) -> Result<(), String> {
        demand.validate()?;
        if demand.status != CognitiveDemandStatus::Open {
            return Err("A new cognitive demand must begin open".into());
        }
        if self.records.contains_key(&demand.id) {
            return Err(format!("Cognitive demand '{}' already exists", demand.id));
        }
        self.updated_at_unix_ms = self.updated_at_unix_ms.max(demand.updated_at_unix_ms);
        self.records.insert(demand.id.clone(), demand);
        Ok(())
    }

    pub fn get(&self, id: &CognitiveDemandId) -> Option<&CognitiveDemand> {
        self.records.get(id)
    }

    pub fn records(&self) -> impl Iterator<Item = &CognitiveDemand> {
        self.records.values()
    }

    pub fn for_goal<'a>(
        &'a self,
        goal_id: &'a str,
    ) -> impl Iterator<Item = &'a CognitiveDemand> + 'a {
        self.records
            .values()
            .filter(move |demand| demand.goal_id == goal_id)
    }

    pub fn assign(
        &mut self,
        id: &CognitiveDemandId,
        tier: WorkerTier,
        worker_session_id: String,
        now_unix_ms: u64,
    ) -> Result<(), String> {
        validate_identifier("Cognitive worker session id", &worker_session_id)?;
        let demand = self.mutable_nonterminal(id, now_unix_ms)?;
        if !matches!(
            demand.status,
            CognitiveDemandStatus::Open | CognitiveDemandStatus::Blocked
        ) {
            return Err("Only an open or blocked cognitive demand can be assigned".into());
        }
        if tier < demand.minimum_tier {
            return Err("Assigned worker is below the cognitive demand minimum".into());
        }
        demand.assigned_tier = Some(tier);
        demand.assigned_worker_session_id = Some(worker_session_id);
        demand.status = CognitiveDemandStatus::Assigned;
        demand.blocker = None;
        demand.updated_at_unix_ms = now_unix_ms;
        self.finish_mutation(now_unix_ms);
        Ok(())
    }

    pub fn start_attempt(
        &mut self,
        id: &CognitiveDemandId,
        attempt_id: String,
        approach_fingerprint: String,
        now_unix_ms: u64,
    ) -> Result<(), String> {
        validate_identifier("Cognitive attempt id", &attempt_id)?;
        validate_nonempty_bounded(
            "Cognitive attempt approach fingerprint",
            &approach_fingerprint,
            4_000,
        )?;
        let demand = self.mutable_nonterminal(id, now_unix_ms)?;
        if demand.status != CognitiveDemandStatus::Assigned {
            return Err("Only an assigned cognitive demand can start an attempt".into());
        }
        if demand
            .attempts
            .iter()
            .any(|attempt| attempt.id == attempt_id)
        {
            return Err("Cognitive attempt id already exists".into());
        }
        if demand.attempts.iter().any(|attempt| {
            attempt.approach_fingerprint == approach_fingerprint
                && matches!(
                    attempt.outcome,
                    CognitiveAttemptOutcome::Running
                        | CognitiveAttemptOutcome::Insufficient
                        | CognitiveAttemptOutcome::Failed
                )
        }) {
            return Err("The same unsuccessful cognitive approach cannot be repeated".into());
        }
        demand.attempts.push(CognitiveAttempt {
            id: attempt_id,
            tier: demand.assigned_tier.expect("assigned tier validated"),
            worker_session_id: demand
                .assigned_worker_session_id
                .clone()
                .expect("assigned session validated"),
            approach_fingerprint,
            outcome: CognitiveAttemptOutcome::Running,
            failure_id: None,
            evidence_references: BTreeSet::new(),
            started_at_unix_ms: now_unix_ms,
            completed_at_unix_ms: None,
        });
        demand.status = CognitiveDemandStatus::Running;
        demand.updated_at_unix_ms = now_unix_ms;
        self.finish_mutation(now_unix_ms);
        Ok(())
    }

    pub fn finish_attempt(
        &mut self,
        id: &CognitiveDemandId,
        outcome: CognitiveAttemptOutcome,
        failure_id: Option<FailureEntryId>,
        evidence_references: BTreeSet<String>,
        now_unix_ms: u64,
    ) -> Result<(), String> {
        if outcome == CognitiveAttemptOutcome::Running {
            return Err("Finishing an attempt requires a terminal attempt outcome".into());
        }
        let demand = self.mutable_nonterminal(id, now_unix_ms)?;
        if demand.status != CognitiveDemandStatus::Running {
            return Err("Only a running cognitive demand can finish an attempt".into());
        }
        let attempt = demand
            .attempts
            .last()
            .ok_or_else(|| "Running cognitive demand has no attempt".to_string())?;
        let mut completed_attempt = attempt.clone();
        completed_attempt.outcome = outcome;
        completed_attempt.failure_id = failure_id;
        completed_attempt.evidence_references = evidence_references;
        completed_attempt.completed_at_unix_ms = Some(now_unix_ms);
        completed_attempt.validate()?;
        *demand
            .attempts
            .last_mut()
            .expect("the completed attempt was just observed") = completed_attempt;
        demand.status = match outcome {
            CognitiveAttemptOutcome::Completed => CognitiveDemandStatus::AwaitingVerification,
            CognitiveAttemptOutcome::Insufficient | CognitiveAttemptOutcome::Failed => {
                CognitiveDemandStatus::Assigned
            }
            CognitiveAttemptOutcome::Running => unreachable!("rejected above"),
        };
        demand.updated_at_unix_ms = now_unix_ms;
        self.finish_mutation(now_unix_ms);
        Ok(())
    }

    pub fn escalate(
        &mut self,
        id: &CognitiveDemandId,
        tier: WorkerTier,
        worker_session_id: String,
        now_unix_ms: u64,
    ) -> Result<(), String> {
        validate_identifier("Cognitive worker session id", &worker_session_id)?;
        let demand = self.mutable_nonterminal(id, now_unix_ms)?;
        if demand.status != CognitiveDemandStatus::Assigned
            || !demand.attempts.last().is_some_and(|attempt| {
                matches!(
                    attempt.outcome,
                    CognitiveAttemptOutcome::Insufficient | CognitiveAttemptOutcome::Failed
                )
            })
        {
            return Err("Escalation requires a finished insufficient or failed attempt".into());
        }
        let current = demand
            .assigned_tier
            .ok_or_else(|| "Cognitive demand has no current tier".to_string())?;
        if tier <= current {
            return Err("Cognitive escalation must move to a stronger tier".into());
        }
        demand.assigned_tier = Some(tier);
        demand.assigned_worker_session_id = Some(worker_session_id);
        demand.updated_at_unix_ms = now_unix_ms;
        self.finish_mutation(now_unix_ms);
        Ok(())
    }

    pub fn release_assignment(
        &mut self,
        id: &CognitiveDemandId,
        now_unix_ms: u64,
    ) -> Result<(), String> {
        let demand = self.mutable_nonterminal(id, now_unix_ms)?;
        if demand.status == CognitiveDemandStatus::Running {
            return Err("A running attempt must be journaled before releasing its worker".into());
        }
        demand.assigned_tier = None;
        demand.assigned_worker_session_id = None;
        demand.status = CognitiveDemandStatus::Open;
        demand.blocker = None;
        demand.updated_at_unix_ms = now_unix_ms;
        self.finish_mutation(now_unix_ms);
        Ok(())
    }

    pub fn add_evidence(
        &mut self,
        id: &CognitiveDemandId,
        evidence: DemandEvidence,
        now_unix_ms: u64,
    ) -> Result<(), String> {
        evidence.validate()?;
        let demand = self.mutable_nonterminal(id, now_unix_ms)?;
        if demand
            .known_evidence
            .iter()
            .any(|existing| existing.reference == evidence.reference)
        {
            return Err("Cognitive demand evidence reference already exists".into());
        }
        demand.known_evidence.push(evidence);
        demand.updated_at_unix_ms = now_unix_ms;
        self.finish_mutation(now_unix_ms);
        Ok(())
    }

    pub fn add_artifact(
        &mut self,
        id: &CognitiveDemandId,
        artifact: DemandArtifact,
        now_unix_ms: u64,
    ) -> Result<(), String> {
        artifact.validate()?;
        let demand = self.mutable_nonterminal(id, now_unix_ms)?;
        if demand
            .artifacts
            .iter()
            .any(|existing| existing.id == artifact.id)
        {
            return Err("Cognitive demand artifact id already exists".into());
        }
        demand.artifacts.push(artifact);
        demand.updated_at_unix_ms = now_unix_ms;
        self.finish_mutation(now_unix_ms);
        Ok(())
    }

    pub fn link_thought(
        &mut self,
        id: &CognitiveDemandId,
        thought_id: String,
        now_unix_ms: u64,
    ) -> Result<bool, String> {
        validate_identifier("Cognitive demand thought id", &thought_id)?;
        let demand = self.mutable_nonterminal(id, now_unix_ms)?;
        let inserted = demand.thought_ids.insert(thought_id);
        if inserted {
            demand.updated_at_unix_ms = now_unix_ms;
            self.finish_mutation(now_unix_ms);
        }
        Ok(inserted)
    }

    pub fn block(
        &mut self,
        id: &CognitiveDemandId,
        blocker: String,
        now_unix_ms: u64,
    ) -> Result<(), String> {
        validate_nonempty_bounded("Cognitive demand blocker", &blocker, 2_000)?;
        let demand = self.mutable_nonterminal(id, now_unix_ms)?;
        if demand.status == CognitiveDemandStatus::Running {
            return Err("A running attempt must finish before the demand can block".into());
        }
        demand.status = CognitiveDemandStatus::Blocked;
        demand.blocker = Some(blocker);
        demand.updated_at_unix_ms = now_unix_ms;
        self.finish_mutation(now_unix_ms);
        Ok(())
    }

    pub fn satisfy(
        &mut self,
        id: &CognitiveDemandId,
        verification_id: VerificationRecordId,
        now_unix_ms: u64,
    ) -> Result<(), String> {
        let demand = self.mutable_nonterminal(id, now_unix_ms)?;
        if demand.status != CognitiveDemandStatus::AwaitingVerification {
            return Err("Only a demand awaiting verification can be satisfied".into());
        }
        demand.status = CognitiveDemandStatus::Satisfied;
        demand.verification_id = Some(verification_id);
        demand.updated_at_unix_ms = now_unix_ms;
        self.finish_mutation(now_unix_ms);
        Ok(())
    }

    pub fn cancel(&mut self, id: &CognitiveDemandId, now_unix_ms: u64) -> Result<(), String> {
        let demand = self.mutable_nonterminal(id, now_unix_ms)?;
        if demand.status == CognitiveDemandStatus::Running {
            return Err(
                "A running attempt must be stopped and journaled before cancellation".into(),
            );
        }
        demand.status = CognitiveDemandStatus::Cancelled;
        demand.assigned_tier = None;
        demand.assigned_worker_session_id = None;
        demand.blocker = None;
        demand.updated_at_unix_ms = now_unix_ms;
        self.finish_mutation(now_unix_ms);
        Ok(())
    }

    pub fn updated_at_unix_ms(&self) -> u64 {
        self.updated_at_unix_ms
    }

    pub fn validate(&self) -> Result<(), String> {
        for (id, demand) in &self.records {
            if id != &demand.id {
                return Err("Cognitive demand key does not match its record".into());
            }
            demand.validate()?;
        }
        Ok(())
    }

    fn mutable_nonterminal(
        &mut self,
        id: &CognitiveDemandId,
        now_unix_ms: u64,
    ) -> Result<&mut CognitiveDemand, String> {
        let demand = self
            .records
            .get_mut(id)
            .ok_or_else(|| format!("Unknown cognitive demand '{id}'"))?;
        if demand.status.is_terminal() {
            return Err("A terminal cognitive demand cannot be changed".into());
        }
        if now_unix_ms < demand.updated_at_unix_ms {
            return Err("Cognitive demand updates cannot move backwards".into());
        }
        Ok(demand)
    }

    fn finish_mutation(&mut self, now_unix_ms: u64) {
        self.updated_at_unix_ms = self.updated_at_unix_ms.max(now_unix_ms);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn demand() -> CognitiveDemand {
        CognitiveDemand {
            id: CognitiveDemandId::new("demand.meridian.cache").unwrap(),
            goal_id: "goal.meridian.cache".into(),
            execution_id: None,
            workspace_id: Some(WorkspaceId::new("workspace.meridian").unwrap()),
            project_id: Some(ProjectId::new("project.meridian").unwrap()),
            need: CognitiveNeed::ResolveArchitectureConflict,
            objective: "Determine a safe invalidation fallback".into(),
            success_criteria: vec!["Produce an evidence-backed recommendation".into()],
            known_evidence: Vec::new(),
            thought_ids: BTreeSet::new(),
            artifacts: Vec::new(),
            authorization_id: AuthorizationEnvelopeId::new("auth.meridian.cache").unwrap(),
            minimum_tier: WorkerTier::Local,
            preferred_tier: WorkerTier::Terra,
            assigned_tier: None,
            assigned_worker_session_id: None,
            status: CognitiveDemandStatus::Open,
            attempts: Vec::new(),
            blocker: None,
            verification_id: None,
            created_at_unix_ms: 100,
            updated_at_unix_ms: 100,
        }
    }

    #[test]
    fn a_failed_attempt_escalates_without_losing_state_or_repeating_its_strategy() {
        let id = CognitiveDemandId::new("demand.meridian.cache").unwrap();
        let mut ledger = CognitiveDemandLedger::default();
        let mut record = demand();
        record.known_evidence.push(DemandEvidence {
            reference: "screen:error-1".into(),
            summary: "The callback mismatch repeated four times".into(),
            observed_at_unix_ms: 100,
        });
        ledger.record(record).unwrap();
        ledger
            .assign(&id, WorkerTier::Luna, "worker.luna.1".into(), 101)
            .unwrap();
        ledger
            .start_attempt(&id, "attempt.1".into(), "edit-local-callback".into(), 102)
            .unwrap();
        ledger
            .finish_attempt(
                &id,
                CognitiveAttemptOutcome::Failed,
                Some(FailureEntryId::new("failure.callback.1").unwrap()),
                BTreeSet::from(["screen:error-2".into()]),
                103,
            )
            .unwrap();
        assert!(
            ledger
                .start_attempt(&id, "attempt.2".into(), "edit-local-callback".into(), 104)
                .is_err()
        );
        ledger
            .escalate(&id, WorkerTier::Terra, "worker.terra.1".into(), 104)
            .unwrap();

        let record = ledger.get(&id).unwrap();
        assert_eq!(record.id, id);
        assert_eq!(record.known_evidence.len(), 1);
        assert_eq!(record.attempts.len(), 1);
        assert_eq!(record.assigned_tier, Some(WorkerTier::Terra));
    }

    #[test]
    fn losing_a_worker_reopens_the_same_demand_with_all_evidence_intact() {
        let id = CognitiveDemandId::new("demand.meridian.cache").unwrap();
        let mut ledger = CognitiveDemandLedger::default();
        ledger.record(demand()).unwrap();
        ledger
            .assign(&id, WorkerTier::Luna, "worker.luna.1".into(), 101)
            .unwrap();
        ledger.release_assignment(&id, 102).unwrap();

        let record = ledger.get(&id).unwrap();
        assert_eq!(record.status, CognitiveDemandStatus::Open);
        assert_eq!(record.id, id);
        assert_eq!(record.objective, "Determine a safe invalidation fallback");
    }

    #[test]
    fn a_worker_completion_cannot_self_certify_the_demand() {
        let id = CognitiveDemandId::new("demand.meridian.cache").unwrap();
        let mut ledger = CognitiveDemandLedger::default();
        ledger.record(demand()).unwrap();
        ledger
            .assign(&id, WorkerTier::Luna, "worker.luna.1".into(), 101)
            .unwrap();
        ledger
            .start_attempt(&id, "attempt.1".into(), "inspect-provider".into(), 102)
            .unwrap();
        ledger
            .finish_attempt(
                &id,
                CognitiveAttemptOutcome::Completed,
                None,
                BTreeSet::from(["artifact:investigation-1".into()]),
                103,
            )
            .unwrap();

        assert_eq!(
            ledger.get(&id).unwrap().status,
            CognitiveDemandStatus::AwaitingVerification
        );
        assert!(ledger.get(&id).unwrap().verification_id.is_none());
    }
}
