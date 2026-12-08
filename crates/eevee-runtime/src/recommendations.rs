use crate::{RegisteredGoalRequest, ToolRegistry};
use eevee_actions::{
    ApprovalRequirement, EvidenceVerdict, GOAL_EXECUTION_SCHEMA_VERSION, GoalExecutionState,
    GoalId, GoalStatus, ProactivityLevel, Recommendation, RecommendationCandidate,
    RecommendationConfidence, RecommendationStatus, RecommendationUrgency, ToolDescriptor,
    ToolRisk,
};
use serde::{Deserialize, Serialize};
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};

pub const RECOMMENDATION_SERVICE_SCHEMA_VERSION: u16 = 1;
pub const MAX_RECOMMENDATIONS: usize = 256;
pub const MAX_RECOMMENDATION_EVALUATIONS: usize = 128;
pub const MAX_RECOMMENDATION_SUPPRESSIONS: usize = 512;
pub const MAX_RECOMMENDATION_SUCCESSORS: usize = 256;
pub const MAX_CANDIDATES_PER_EVALUATION: usize = 64;

const MAX_EVALUATION_REASON_CHARS: usize = 1_000;
const MAX_SIMILARITY_TOKENS: usize = 96;
const PARAPHRASE_SIMILARITY_BASIS_POINTS: usize = 7_000;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RecommendationEvaluationOutcome {
    RecommendationsAvailable,
    NoMeaningfulRecommendation,
    InsufficientData,
    EvaluationFailed,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CandidateDispositionKind {
    Activated,
    SupersededPredecessor,
    SuppressedDuplicate,
    SuppressedParaphrase,
    SuppressedCooldown,
    SuppressedInFlight,
    BelowThreshold,
    Expired,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CandidateDisposition {
    pub recommendation_id: String,
    pub kind: CandidateDispositionKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub related_recommendation_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry_after_unix_ms: Option<u64>,
}

impl CandidateDisposition {
    fn validate(&self) -> Result<(), String> {
        validate_identifier(
            "Candidate disposition recommendation id",
            &self.recommendation_id,
        )?;
        if let Some(related) = self.related_recommendation_id.as_deref() {
            validate_identifier("Candidate disposition related recommendation id", related)?;
        }
        if self.kind == CandidateDispositionKind::SuppressedCooldown
            && self.retry_after_unix_ms.is_none()
        {
            return Err("A cooldown disposition requires a retry time".into());
        }
        if self.kind != CandidateDispositionKind::SuppressedCooldown
            && self.retry_after_unix_ms.is_some()
        {
            return Err("Only a cooldown disposition may include a retry time".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RecommendationEvaluation {
    pub id: String,
    pub outcome: RecommendationEvaluationOutcome,
    pub evaluated_at_unix_ms: u64,
    pub candidate_count: usize,
    #[serde(default)]
    pub available_recommendation_ids: Vec<String>,
    #[serde(default)]
    pub surfaced_recommendation_ids: Vec<String>,
    #[serde(default)]
    pub dispositions: Vec<CandidateDisposition>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

impl RecommendationEvaluation {
    fn validate(&self) -> Result<(), String> {
        validate_identifier("Recommendation evaluation id", &self.id)?;
        if self.evaluated_at_unix_ms == 0 {
            return Err("Recommendation evaluation requires a timestamp".into());
        }
        if self.candidate_count > MAX_CANDIDATES_PER_EVALUATION {
            return Err(format!(
                "Recommendation evaluation cannot contain more than {MAX_CANDIDATES_PER_EVALUATION} candidates"
            ));
        }
        if self.dispositions.len() > self.candidate_count {
            return Err(
                "Recommendation evaluation dispositions cannot exceed its candidate count".into(),
            );
        }
        validate_unique_identifiers(
            "available recommendation",
            &self.available_recommendation_ids,
        )?;
        validate_unique_identifiers("surfaced recommendation", &self.surfaced_recommendation_ids)?;
        if self
            .surfaced_recommendation_ids
            .iter()
            .any(|id| !self.available_recommendation_ids.contains(id))
        {
            return Err("Surfaced recommendations must be available recommendations".into());
        }
        for disposition in &self.dispositions {
            disposition.validate()?;
        }
        validate_optional_reason(self.reason.as_deref())?;
        match self.outcome {
            RecommendationEvaluationOutcome::RecommendationsAvailable => {
                if self.available_recommendation_ids.is_empty() {
                    return Err(
                        "A recommendations-available evaluation must identify a recommendation"
                            .into(),
                    );
                }
            }
            RecommendationEvaluationOutcome::NoMeaningfulRecommendation => {
                if !self.available_recommendation_ids.is_empty() {
                    return Err(
                        "A no-meaningful-recommendation evaluation cannot claim availability"
                            .into(),
                    );
                }
            }
            RecommendationEvaluationOutcome::InsufficientData
            | RecommendationEvaluationOutcome::EvaluationFailed => {
                if !self.available_recommendation_ids.is_empty() {
                    return Err(
                        "An unsuccessful evaluation cannot claim recommendation availability"
                            .into(),
                    );
                }
                if self
                    .reason
                    .as_deref()
                    .is_none_or(|reason| reason.trim().is_empty())
                {
                    return Err(
                        "Insufficient-data and failed evaluations require an honest reason".into(),
                    );
                }
            }
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SuppressionDisposition {
    Rejected,
    Dismissed,
    Ignored,
    Expired,
    Completed,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RecommendationSuppression {
    pub recommendation_id: String,
    pub semantic_identity: String,
    pub material_key: String,
    pub disposition: SuppressionDisposition,
    pub recorded_at_unix_ms: u64,
    pub cooldown_until_unix_ms: u64,
}

impl RecommendationSuppression {
    fn validate(&self) -> Result<(), String> {
        validate_identifier("Suppressed recommendation id", &self.recommendation_id)?;
        validate_identifier(
            "Suppressed recommendation semantic identity",
            &self.semantic_identity,
        )?;
        validate_identifier("Suppressed recommendation material key", &self.material_key)?;
        if self.recorded_at_unix_ms == 0 {
            return Err("Recommendation suppression requires a timestamp".into());
        }
        if self.cooldown_until_unix_ms < self.recorded_at_unix_ms {
            return Err("Recommendation suppression cooldown cannot predate disposition".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RecommendationSuccessor {
    pub predecessor_id: String,
    pub successor_id: String,
    pub recorded_at_unix_ms: u64,
}

impl RecommendationSuccessor {
    fn validate(&self) -> Result<(), String> {
        validate_identifier("Recommendation predecessor id", &self.predecessor_id)?;
        validate_identifier("Recommendation successor id", &self.successor_id)?;
        if self.predecessor_id == self.successor_id {
            return Err("A recommendation cannot supersede itself".into());
        }
        if self.recorded_at_unix_ms == 0 {
            return Err("Recommendation successor relationship requires a timestamp".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct RecommendationEvaluationResult {
    pub evaluation: RecommendationEvaluation,
    pub surfaced: Vec<Recommendation>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RecommendationGoalSync {
    NoChange,
    Executing,
    ActionBlocked,
    Completed,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RecommendationService {
    #[serde(default = "current_schema_version")]
    schema_version: u16,
    #[serde(default)]
    proactivity: ProactivityLevel,
    #[serde(default)]
    recommendations: BTreeMap<String, Recommendation>,
    #[serde(default)]
    evaluations: Vec<RecommendationEvaluation>,
    #[serde(default)]
    suppressions: Vec<RecommendationSuppression>,
    #[serde(default)]
    successors: Vec<RecommendationSuccessor>,
    #[serde(default)]
    last_surfaced_at_unix_ms: BTreeMap<String, u64>,
    #[serde(default)]
    last_automatic_material_fingerprints: BTreeMap<String, String>,
    #[serde(default)]
    next_evaluation_sequence: u64,
}

impl Default for RecommendationService {
    fn default() -> Self {
        Self {
            schema_version: RECOMMENDATION_SERVICE_SCHEMA_VERSION,
            proactivity: ProactivityLevel::ChiefOfStaff,
            recommendations: BTreeMap::new(),
            evaluations: Vec::new(),
            suppressions: Vec::new(),
            successors: Vec::new(),
            last_surfaced_at_unix_ms: BTreeMap::new(),
            last_automatic_material_fingerprints: BTreeMap::new(),
            next_evaluation_sequence: 0,
        }
    }
}

impl RecommendationService {
    pub fn schema_version(&self) -> u16 {
        self.schema_version
    }

    pub fn proactivity(&self) -> ProactivityLevel {
        self.proactivity
    }

    pub fn set_proactivity(&mut self, proactivity: ProactivityLevel) {
        self.proactivity = proactivity;
    }

    pub fn should_evaluate_material_changes_automatically(&self) -> bool {
        self.proactivity
            .policy()
            .automatically_evaluate_material_changes
    }

    pub fn should_evaluate_automatic_material_change(
        &self,
        source_id: &str,
        material_fingerprint: &str,
    ) -> Result<bool, String> {
        validate_automatic_material_identity(source_id, material_fingerprint)?;
        Ok(self.should_evaluate_material_changes_automatically()
            && self
                .last_automatic_material_fingerprints
                .get(source_id)
                .is_none_or(|observed| observed != material_fingerprint))
    }

    pub fn record_automatic_material_evaluation(
        &mut self,
        source_id: impl Into<String>,
        material_fingerprint: impl Into<String>,
    ) -> Result<(), String> {
        let source_id = source_id.into();
        let material_fingerprint = material_fingerprint.into();
        validate_automatic_material_identity(&source_id, &material_fingerprint)?;
        if !self
            .last_automatic_material_fingerprints
            .contains_key(&source_id)
            && self.last_automatic_material_fingerprints.len() >= 32
        {
            return Err("Automatic recommendation material sources are bounded to 32".into());
        }
        self.last_automatic_material_fingerprints
            .insert(source_id, material_fingerprint);
        self.validate_durable_state()
    }

    pub fn recommendation(&self, recommendation_id: &str) -> Option<&Recommendation> {
        self.recommendations.get(recommendation_id)
    }

    pub fn recommendations(&self) -> impl Iterator<Item = &Recommendation> {
        self.recommendations.values()
    }

    pub fn evaluations(&self) -> &[RecommendationEvaluation] {
        &self.evaluations
    }

    pub fn suppressions(&self) -> &[RecommendationSuppression] {
        &self.suppressions
    }

    pub fn successors(&self) -> &[RecommendationSuccessor] {
        &self.successors
    }

    pub fn to_durable_json(&self) -> Result<String, String> {
        self.validate_durable_state()?;
        serde_json::to_string(self).map_err(|error| error.to_string())
    }

    pub fn from_durable_json(value: &str) -> Result<Self, String> {
        let service = serde_json::from_str::<Self>(value).map_err(|error| error.to_string())?;
        service.validate_durable_state()?;
        Ok(service)
    }

    pub fn validate_durable_state(&self) -> Result<(), String> {
        if self.schema_version != RECOMMENDATION_SERVICE_SCHEMA_VERSION {
            return Err(format!(
                "Unsupported recommendation service schema version {}; expected {}",
                self.schema_version, RECOMMENDATION_SERVICE_SCHEMA_VERSION
            ));
        }
        if self.recommendations.len() > MAX_RECOMMENDATIONS {
            return Err(format!(
                "Recommendation state cannot contain more than {MAX_RECOMMENDATIONS} recommendations"
            ));
        }
        if self.evaluations.len() > MAX_RECOMMENDATION_EVALUATIONS {
            return Err(format!(
                "Recommendation state cannot contain more than {MAX_RECOMMENDATION_EVALUATIONS} evaluations"
            ));
        }
        if self.suppressions.len() > MAX_RECOMMENDATION_SUPPRESSIONS {
            return Err(format!(
                "Recommendation state cannot contain more than {MAX_RECOMMENDATION_SUPPRESSIONS} suppressions"
            ));
        }
        if self.successors.len() > MAX_RECOMMENDATION_SUCCESSORS {
            return Err(format!(
                "Recommendation state cannot contain more than {MAX_RECOMMENDATION_SUCCESSORS} successor relationships"
            ));
        }

        for (id, recommendation) in &self.recommendations {
            recommendation.validate()?;
            if id != recommendation.id.as_str() {
                return Err("Recommendation map key does not match its recommendation id".into());
            }
        }

        let mut prior_evaluation_time = 0;
        let mut evaluation_ids = BTreeSet::new();
        for evaluation in &self.evaluations {
            evaluation.validate()?;
            if evaluation.evaluated_at_unix_ms < prior_evaluation_time {
                return Err("Recommendation evaluation timestamps must be monotonic".into());
            }
            if !evaluation_ids.insert(evaluation.id.as_str()) {
                return Err("Recommendation evaluation ids must be unique".into());
            }
            prior_evaluation_time = evaluation.evaluated_at_unix_ms;
        }
        for suppression in &self.suppressions {
            suppression.validate()?;
        }
        let mut successor_ids = BTreeSet::new();
        for successor in &self.successors {
            successor.validate()?;
            if !successor_ids.insert(successor.successor_id.as_str()) {
                return Err("A recommendation may have only one predecessor".into());
            }
        }
        if self.last_surfaced_at_unix_ms.len() > MAX_RECOMMENDATIONS {
            return Err("Recommendation surface cooldown history is not bounded".into());
        }
        for semantic_identity in self.last_surfaced_at_unix_ms.keys() {
            validate_identifier(
                "Recommendation surface semantic identity",
                semantic_identity,
            )?;
        }
        if self.last_automatic_material_fingerprints.len() > 32 {
            return Err("Automatic recommendation material sources are not bounded".into());
        }
        for (source_id, material_fingerprint) in &self.last_automatic_material_fingerprints {
            validate_automatic_material_identity(source_id, material_fingerprint)?;
        }
        Ok(())
    }

    pub fn evaluate_candidates(
        &mut self,
        candidates: Vec<RecommendationCandidate>,
        registry: &ToolRegistry,
        now_unix_ms: u64,
    ) -> Result<RecommendationEvaluationResult, String> {
        self.validate_durable_state()?;
        validate_timestamp("Recommendation evaluation", now_unix_ms)?;
        if candidates.len() > MAX_CANDIDATES_PER_EVALUATION {
            return self.record_failed_evaluation(
                candidates.len(),
                format!(
                    "Recommendation evaluation exceeds the {MAX_CANDIDATES_PER_EVALUATION}-candidate limit"
                ),
                now_unix_ms,
            );
        }

        let mut candidate_ids = BTreeSet::new();
        let mut prepared = Vec::with_capacity(candidates.len());
        for candidate in candidates {
            if !candidate_ids.insert(candidate.id.as_str().to_string()) {
                return self.record_failed_evaluation(
                    candidate_ids.len().saturating_add(1),
                    format!(
                        "Recommendation candidate id '{}' appears more than once",
                        candidate.id
                    ),
                    now_unix_ms,
                );
            }
            let prepared_candidate = match PreparedCandidate::new(candidate, registry, now_unix_ms)
            {
                Ok(candidate) => candidate,
                Err(error) => {
                    return self.record_failed_evaluation(candidate_ids.len(), error, now_unix_ms);
                }
            };
            prepared.push(prepared_candidate);
        }

        prepared.sort_by(prepared_candidate_order);
        let candidate_count = prepared.len();
        let mut next = self.clone();
        let mut dispositions = Vec::with_capacity(candidate_count);
        let threshold = next.proactivity.policy().minimum_rank_basis_points;

        for candidate in prepared {
            if candidate.expired {
                dispositions.push(CandidateDisposition {
                    recommendation_id: candidate.candidate.id.to_string(),
                    kind: CandidateDispositionKind::Expired,
                    related_recommendation_id: None,
                    retry_after_unix_ms: None,
                });
                continue;
            }
            if candidate.rank_basis_points < threshold {
                dispositions.push(CandidateDisposition {
                    recommendation_id: candidate.candidate.id.to_string(),
                    kind: CandidateDispositionKind::BelowThreshold,
                    related_recommendation_id: None,
                    retry_after_unix_ms: None,
                });
                continue;
            }
            match next.activate_candidate(candidate, now_unix_ms) {
                Ok(disposition) => dispositions.push(disposition),
                Err(error) => {
                    return self.record_failed_evaluation(candidate_count, error, now_unix_ms);
                }
            }
        }

        next.prune_recommendations()?;
        next.prune_histories();
        let available = next.ranked_available_at(now_unix_ms, MAX_RECOMMENDATIONS);
        let available_ids = available
            .iter()
            .map(|recommendation| recommendation.id.to_string())
            .collect::<Vec<_>>();
        let surfaced = next.select_automatic_surfaces(&available, now_unix_ms);
        let surfaced_ids = surfaced
            .iter()
            .map(|recommendation| recommendation.id.to_string())
            .collect::<Vec<_>>();
        let outcome = if available_ids.is_empty() {
            RecommendationEvaluationOutcome::NoMeaningfulRecommendation
        } else {
            RecommendationEvaluationOutcome::RecommendationsAvailable
        };
        let reason =
            (outcome == RecommendationEvaluationOutcome::NoMeaningfulRecommendation).then(|| {
                if candidate_count == 0 {
                    "No evidence-backed recommendation candidates were produced.".into()
                } else {
                    "No candidate passed ranking and suppression policy.".into()
                }
            });
        let evaluation = next.push_evaluation(
            outcome,
            candidate_count,
            available_ids,
            surfaced_ids,
            dispositions,
            reason,
            now_unix_ms,
        )?;
        next.validate_durable_state()?;
        *self = next;
        Ok(RecommendationEvaluationResult {
            evaluation,
            surfaced,
        })
    }

    pub fn record_insufficient_data(
        &mut self,
        reason: impl Into<String>,
        now_unix_ms: u64,
    ) -> Result<RecommendationEvaluationResult, String> {
        self.record_non_candidate_evaluation(
            RecommendationEvaluationOutcome::InsufficientData,
            reason.into(),
            now_unix_ms,
        )
    }

    pub fn record_evaluation_failure(
        &mut self,
        reason: impl Into<String>,
        now_unix_ms: u64,
    ) -> Result<RecommendationEvaluationResult, String> {
        self.record_non_candidate_evaluation(
            RecommendationEvaluationOutcome::EvaluationFailed,
            reason.into(),
            now_unix_ms,
        )
    }

    pub fn ranked_available_at(&self, now_unix_ms: u64, limit: usize) -> Vec<Recommendation> {
        if limit == 0 {
            return Vec::new();
        }
        let mut recommendations = self
            .recommendations
            .values()
            .filter(|recommendation| {
                matches!(
                    recommendation.status,
                    RecommendationStatus::Active
                        | RecommendationStatus::Accepted
                        | RecommendationStatus::Executing
                        | RecommendationStatus::ActionBlocked
                ) && !recommendation.is_expired_at(now_unix_ms)
            })
            .cloned()
            .collect::<Vec<_>>();
        recommendations.sort_by(recommendation_order);
        recommendations
            .into_iter()
            .take(limit.min(MAX_RECOMMENDATIONS))
            .collect()
    }

    pub fn accept(
        &mut self,
        recommendation_id: &str,
        actor: impl Into<String>,
        reason: impl Into<String>,
        now_unix_ms: u64,
    ) -> Result<Recommendation, String> {
        self.transition_disposition(
            recommendation_id,
            RecommendationStatus::Accepted,
            actor.into(),
            reason.into(),
            now_unix_ms,
        )
    }

    pub fn reject(
        &mut self,
        recommendation_id: &str,
        actor: impl Into<String>,
        reason: impl Into<String>,
        now_unix_ms: u64,
    ) -> Result<Recommendation, String> {
        self.transition_disposition(
            recommendation_id,
            RecommendationStatus::Rejected,
            actor.into(),
            reason.into(),
            now_unix_ms,
        )
    }

    pub fn dismiss(
        &mut self,
        recommendation_id: &str,
        actor: impl Into<String>,
        reason: impl Into<String>,
        now_unix_ms: u64,
    ) -> Result<Recommendation, String> {
        self.transition_disposition(
            recommendation_id,
            RecommendationStatus::Dismissed,
            actor.into(),
            reason.into(),
            now_unix_ms,
        )
    }

    pub fn ignore(
        &mut self,
        recommendation_id: &str,
        actor: impl Into<String>,
        reason: impl Into<String>,
        now_unix_ms: u64,
    ) -> Result<Recommendation, String> {
        self.transition_disposition(
            recommendation_id,
            RecommendationStatus::Ignored,
            actor.into(),
            reason.into(),
            now_unix_ms,
        )
    }

    pub fn expire_due(&mut self, now_unix_ms: u64) -> Result<Vec<String>, String> {
        self.validate_durable_state()?;
        validate_timestamp("Recommendation expiration", now_unix_ms)?;
        let ids = self
            .recommendations
            .values()
            .filter(|recommendation| {
                matches!(
                    recommendation.status,
                    RecommendationStatus::Active | RecommendationStatus::Accepted
                ) && recommendation.is_expired_at(now_unix_ms)
            })
            .map(|recommendation| recommendation.id.to_string())
            .collect::<Vec<_>>();
        let mut next = self.clone();
        for id in &ids {
            next.transition_disposition(
                id,
                RecommendationStatus::Expired,
                "eevee-runtime".into(),
                "Recommendation lifetime elapsed".into(),
                now_unix_ms,
            )?;
        }
        next.validate_durable_state()?;
        *self = next;
        Ok(ids)
    }

    pub fn prepare_registered_goal_request(
        &self,
        recommendation_id: &str,
        registry: &ToolRegistry,
        now_unix_ms: u64,
    ) -> Result<RegisteredGoalRequest, String> {
        let recommendation = self
            .recommendations
            .get(recommendation_id)
            .ok_or_else(|| format!("Unknown recommendation '{recommendation_id}'"))?;
        recommendation.validate()?;
        if recommendation.status != RecommendationStatus::Accepted {
            return Err("Only an accepted recommendation can prepare an execution goal".into());
        }
        if recommendation.is_expired_at(now_unix_ms) {
            return Err("An expired recommendation cannot prepare an execution goal".into());
        }
        if recommendation.execution_goal_id.is_some() {
            return Err("This recommendation is already linked to an execution goal".into());
        }
        let action = recommendation
            .proposed_action
            .as_ref()
            .ok_or_else(|| "This recommendation has no typed action to execute".to_string())?;
        registry.validate_input(&action.tool_id, &action.arguments)?;
        let descriptor = registry.require_available(&action.tool_id)?;
        let current_requires_approval = registry_requires_approval(descriptor);
        if current_requires_approval != recommendation.requires_approval {
            return Err(
                "The registered tool approval policy changed; reevaluate the recommendation".into(),
            );
        }
        Ok(RegisteredGoalRequest {
            owner_request: format!(
                "Execute accepted recommendation '{}': {}",
                recommendation.id, recommendation.title
            ),
            objective: recommendation.summary.clone(),
            tool_id: action.tool_id.clone(),
            arguments: action.arguments.clone(),
            exact_scope: Some(action.exact_scope.clone()),
            consequence: Some(action.consequence.clone()),
            context_fingerprint: Some(recommendation.material_identity.clone()),
        })
    }

    pub fn link_execution_goal(
        &mut self,
        recommendation_id: &str,
        goal_id: &GoalId,
        now_unix_ms: u64,
    ) -> Result<Recommendation, String> {
        self.validate_durable_state()?;
        let current = self
            .recommendations
            .get(recommendation_id)
            .ok_or_else(|| format!("Unknown recommendation '{recommendation_id}'"))?;
        if current.execution_goal_id.is_some() {
            return Err("A recommendation can link an execution goal only once".into());
        }
        if current.status != RecommendationStatus::Accepted {
            return Err("Only an accepted recommendation can link an execution goal".into());
        }
        if current.is_expired_at(now_unix_ms) {
            return Err("An expired recommendation cannot link an execution goal".into());
        }
        let mut updated = current.clone();
        updated.transition(
            RecommendationStatus::Executing,
            "eevee-runtime",
            "Accepted action was registered as a durable execution goal",
            now_unix_ms,
            Some(goal_id.to_string()),
        )?;
        self.recommendations
            .insert(recommendation_id.into(), updated.clone());
        self.validate_durable_state()?;
        Ok(updated)
    }

    pub fn sync_linked_goal(
        &mut self,
        recommendation_id: &str,
        goal: &GoalExecutionState,
        now_unix_ms: u64,
    ) -> Result<RecommendationGoalSync, String> {
        self.validate_durable_state()?;
        if goal.schema_version != GOAL_EXECUTION_SCHEMA_VERSION {
            return Err("Linked goal uses an unsupported durable schema version".into());
        }
        let current = self
            .recommendations
            .get(recommendation_id)
            .ok_or_else(|| format!("Unknown recommendation '{recommendation_id}'"))?
            .clone();
        let linked_goal_id = current
            .execution_goal_id
            .as_deref()
            .ok_or_else(|| "Recommendation is not linked to an execution goal".to_string())?;
        if linked_goal_id != goal.id.as_str() {
            return Err("Linked goal does not match this recommendation".into());
        }
        if current.status == RecommendationStatus::Completed {
            return Ok(RecommendationGoalSync::NoChange);
        }
        if !matches!(
            current.status,
            RecommendationStatus::Executing | RecommendationStatus::ActionBlocked
        ) {
            return Err("Only an executing recommendation can synchronize goal state".into());
        }

        let mut updated = current;
        let outcome = match goal.status {
            GoalStatus::Completed if goal_completion_is_verified(goal) => {
                if updated.status == RecommendationStatus::ActionBlocked {
                    updated.transition(
                        RecommendationStatus::Executing,
                        "eevee-runtime",
                        "Linked goal resumed and reached verification",
                        now_unix_ms,
                        Some(goal.id.to_string()),
                    )?;
                }
                updated.transition(
                    RecommendationStatus::Completed,
                    "eevee-runtime",
                    "Linked goal completed with direct verified criterion evidence",
                    now_unix_ms,
                    Some(goal.id.to_string()),
                )?;
                RecommendationGoalSync::Completed
            }
            GoalStatus::Blocked | GoalStatus::Failed | GoalStatus::Cancelled => {
                if updated.status == RecommendationStatus::Executing {
                    updated.transition(
                        RecommendationStatus::ActionBlocked,
                        "eevee-runtime",
                        format!("Linked goal ended in {:?}", goal.status),
                        now_unix_ms,
                        Some(goal.id.to_string()),
                    )?;
                    RecommendationGoalSync::ActionBlocked
                } else {
                    RecommendationGoalSync::NoChange
                }
            }
            GoalStatus::Completed => {
                if updated.status == RecommendationStatus::Executing {
                    updated.transition(
                        RecommendationStatus::ActionBlocked,
                        "eevee-runtime",
                        "Linked goal claimed completion without sufficient verified evidence",
                        now_unix_ms,
                        Some(goal.id.to_string()),
                    )?;
                    RecommendationGoalSync::ActionBlocked
                } else {
                    RecommendationGoalSync::NoChange
                }
            }
            GoalStatus::Executing | GoalStatus::Verifying
                if updated.status == RecommendationStatus::ActionBlocked =>
            {
                updated.transition(
                    RecommendationStatus::Executing,
                    "eevee-runtime",
                    "Linked goal resumed execution",
                    now_unix_ms,
                    Some(goal.id.to_string()),
                )?;
                RecommendationGoalSync::Executing
            }
            GoalStatus::Queued
            | GoalStatus::Planning
            | GoalStatus::Executing
            | GoalStatus::Verifying
            | GoalStatus::AwaitingApproval => RecommendationGoalSync::NoChange,
        };

        if outcome != RecommendationGoalSync::NoChange {
            self.recommendations
                .insert(recommendation_id.into(), updated.clone());
            if outcome == RecommendationGoalSync::Completed {
                self.add_suppression(&updated, SuppressionDisposition::Completed);
            }
            self.validate_durable_state()?;
        }
        Ok(outcome)
    }

    fn record_non_candidate_evaluation(
        &mut self,
        outcome: RecommendationEvaluationOutcome,
        reason: String,
        now_unix_ms: u64,
    ) -> Result<RecommendationEvaluationResult, String> {
        self.validate_durable_state()?;
        validate_timestamp("Recommendation evaluation", now_unix_ms)?;
        validate_reason(&reason)?;
        let evaluation = self.push_evaluation(
            outcome,
            0,
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Some(reason),
            now_unix_ms,
        )?;
        self.validate_durable_state()?;
        Ok(RecommendationEvaluationResult {
            evaluation,
            surfaced: Vec::new(),
        })
    }

    fn record_failed_evaluation(
        &mut self,
        candidate_count: usize,
        reason: String,
        now_unix_ms: u64,
    ) -> Result<RecommendationEvaluationResult, String> {
        validate_reason(&reason)?;
        let evaluation = self.push_evaluation(
            RecommendationEvaluationOutcome::EvaluationFailed,
            candidate_count.min(MAX_CANDIDATES_PER_EVALUATION),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Some(reason),
            now_unix_ms,
        )?;
        self.validate_durable_state()?;
        Ok(RecommendationEvaluationResult {
            evaluation,
            surfaced: Vec::new(),
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn push_evaluation(
        &mut self,
        outcome: RecommendationEvaluationOutcome,
        candidate_count: usize,
        available_recommendation_ids: Vec<String>,
        surfaced_recommendation_ids: Vec<String>,
        dispositions: Vec<CandidateDisposition>,
        reason: Option<String>,
        now_unix_ms: u64,
    ) -> Result<RecommendationEvaluation, String> {
        if self
            .evaluations
            .last()
            .is_some_and(|evaluation| evaluation.evaluated_at_unix_ms > now_unix_ms)
        {
            return Err("Recommendation evaluations must be recorded monotonically".into());
        }
        self.next_evaluation_sequence = self.next_evaluation_sequence.saturating_add(1);
        let evaluation = RecommendationEvaluation {
            id: format!(
                "recommendation-evaluation-{now_unix_ms}-{}",
                self.next_evaluation_sequence
            ),
            outcome,
            evaluated_at_unix_ms: now_unix_ms,
            candidate_count,
            available_recommendation_ids,
            surfaced_recommendation_ids,
            dispositions,
            reason,
        };
        evaluation.validate()?;
        self.evaluations.push(evaluation.clone());
        truncate_oldest(&mut self.evaluations, MAX_RECOMMENDATION_EVALUATIONS);
        Ok(evaluation)
    }

    fn activate_candidate(
        &mut self,
        prepared: PreparedCandidate,
        now_unix_ms: u64,
    ) -> Result<CandidateDisposition, String> {
        let recommendation_id = prepared.candidate.id.to_string();
        let semantic_identity = prepared.semantic_identity.clone();
        let material_key = candidate_material_key(&prepared.candidate);

        if let Some(existing) = self.recommendations.get(&recommendation_id) {
            if existing.semantic_identity == semantic_identity
                && recommendation_material_key(existing) == material_key
            {
                return Ok(CandidateDisposition {
                    recommendation_id,
                    kind: CandidateDispositionKind::SuppressedDuplicate,
                    related_recommendation_id: Some(existing.id.to_string()),
                    retry_after_unix_ms: None,
                });
            }
            return Err(format!(
                "Recommendation id '{}' is already bound to different content",
                prepared.candidate.id
            ));
        }

        let matching = self.find_matching_recommendation(&prepared.candidate, &semantic_identity);
        if let Some((existing_id, match_kind)) = matching {
            let existing = self
                .recommendations
                .get(&existing_id)
                .expect("matched recommendation remains present")
                .clone();
            let unchanged = recommendation_material_key(&existing) == material_key;
            if unchanged {
                return Ok(CandidateDisposition {
                    recommendation_id,
                    kind: match match_kind {
                        MatchKind::Semantic => CandidateDispositionKind::SuppressedDuplicate,
                        MatchKind::Paraphrase => CandidateDispositionKind::SuppressedParaphrase,
                    },
                    related_recommendation_id: Some(existing_id),
                    retry_after_unix_ms: None,
                });
            }
            if matches!(
                existing.status,
                RecommendationStatus::Accepted | RecommendationStatus::Executing
            ) {
                return Ok(CandidateDisposition {
                    recommendation_id,
                    kind: CandidateDispositionKind::SuppressedInFlight,
                    related_recommendation_id: Some(existing_id),
                    retry_after_unix_ms: None,
                });
            }
            if existing.status.is_terminal() {
                let cooldown_until = self.latest_cooldown_for(&existing).unwrap_or_else(|| {
                    existing
                        .updated_at_unix_ms
                        .saturating_add(self.proactivity.policy().cooldown_ms)
                });
                if now_unix_ms < cooldown_until {
                    return Ok(CandidateDisposition {
                        recommendation_id,
                        kind: CandidateDispositionKind::SuppressedCooldown,
                        related_recommendation_id: Some(existing_id),
                        retry_after_unix_ms: Some(cooldown_until),
                    });
                }
            }

            let mut predecessor = existing;
            if matches!(
                predecessor.status,
                RecommendationStatus::Active | RecommendationStatus::ActionBlocked
            ) {
                predecessor.transition(
                    RecommendationStatus::Superseded,
                    "eevee-runtime",
                    "Materially changed evidence produced a successor recommendation",
                    now_unix_ms,
                    predecessor.execution_goal_id.clone(),
                )?;
                self.recommendations
                    .insert(existing_id.clone(), predecessor);
            }
            let activated = Recommendation::activate(
                prepared.candidate,
                prepared.requires_approval,
                now_unix_ms,
            )?;
            self.recommendations
                .insert(recommendation_id.clone(), activated);
            self.add_successor(existing_id.clone(), recommendation_id.clone(), now_unix_ms)?;
            return Ok(CandidateDisposition {
                recommendation_id,
                kind: CandidateDispositionKind::SupersededPredecessor,
                related_recommendation_id: Some(existing_id),
                retry_after_unix_ms: None,
            });
        }

        let activated =
            Recommendation::activate(prepared.candidate, prepared.requires_approval, now_unix_ms)?;
        self.recommendations
            .insert(recommendation_id.clone(), activated);
        Ok(CandidateDisposition {
            recommendation_id,
            kind: CandidateDispositionKind::Activated,
            related_recommendation_id: None,
            retry_after_unix_ms: None,
        })
    }

    fn find_matching_recommendation(
        &self,
        candidate: &RecommendationCandidate,
        semantic_identity: &str,
    ) -> Option<(String, MatchKind)> {
        let mut recommendations = self.recommendations.values().collect::<Vec<_>>();
        recommendations.sort_by_key(|recommendation| {
            (
                Reverse(recommendation.updated_at_unix_ms),
                recommendation.id.to_string(),
            )
        });
        if let Some(exact) = recommendations
            .iter()
            .find(|recommendation| recommendation.semantic_identity == semantic_identity)
        {
            return Some((exact.id.to_string(), MatchKind::Semantic));
        }
        recommendations
            .into_iter()
            .find(|recommendation| is_paraphrase(candidate, recommendation))
            .map(|recommendation| (recommendation.id.to_string(), MatchKind::Paraphrase))
    }

    fn transition_disposition(
        &mut self,
        recommendation_id: &str,
        status: RecommendationStatus,
        actor: String,
        reason: String,
        now_unix_ms: u64,
    ) -> Result<Recommendation, String> {
        self.validate_durable_state()?;
        let current = self
            .recommendations
            .get(recommendation_id)
            .ok_or_else(|| format!("Unknown recommendation '{recommendation_id}'"))?
            .clone();
        if status != RecommendationStatus::Expired && current.is_expired_at(now_unix_ms) {
            let mut expired = current;
            expired.transition(
                RecommendationStatus::Expired,
                "eevee-runtime",
                "Recommendation lifetime elapsed",
                now_unix_ms,
                expired.execution_goal_id.clone(),
            )?;
            self.recommendations
                .insert(recommendation_id.into(), expired.clone());
            self.add_suppression(&expired, SuppressionDisposition::Expired);
            return Err("Recommendation expired before the requested disposition".into());
        }
        let mut updated = current;
        updated.transition(
            status,
            actor,
            reason,
            now_unix_ms,
            updated.execution_goal_id.clone(),
        )?;
        self.recommendations
            .insert(recommendation_id.into(), updated.clone());
        if let Some(disposition) = suppression_disposition(status) {
            self.add_suppression(&updated, disposition);
        }
        self.prune_histories();
        self.validate_durable_state()?;
        Ok(updated)
    }

    fn add_suppression(
        &mut self,
        recommendation: &Recommendation,
        disposition: SuppressionDisposition,
    ) {
        self.suppressions.push(RecommendationSuppression {
            recommendation_id: recommendation.id.to_string(),
            semantic_identity: recommendation.semantic_identity.clone(),
            material_key: recommendation_material_key(recommendation),
            disposition,
            recorded_at_unix_ms: recommendation.updated_at_unix_ms,
            cooldown_until_unix_ms: recommendation
                .updated_at_unix_ms
                .saturating_add(self.proactivity.policy().cooldown_ms),
        });
        truncate_oldest(&mut self.suppressions, MAX_RECOMMENDATION_SUPPRESSIONS);
    }

    fn latest_cooldown_for(&self, recommendation: &Recommendation) -> Option<u64> {
        self.suppressions
            .iter()
            .rev()
            .find(|suppression| suppression.recommendation_id == recommendation.id.as_str())
            .map(|suppression| suppression.cooldown_until_unix_ms)
    }

    fn add_successor(
        &mut self,
        predecessor_id: String,
        successor_id: String,
        now_unix_ms: u64,
    ) -> Result<(), String> {
        let successor = RecommendationSuccessor {
            predecessor_id,
            successor_id,
            recorded_at_unix_ms: now_unix_ms,
        };
        successor.validate()?;
        self.successors.push(successor);
        truncate_oldest(&mut self.successors, MAX_RECOMMENDATION_SUCCESSORS);
        Ok(())
    }

    fn select_automatic_surfaces(
        &mut self,
        available: &[Recommendation],
        now_unix_ms: u64,
    ) -> Vec<Recommendation> {
        let policy = self.proactivity.policy();
        if !policy.automatically_surface {
            return Vec::new();
        }
        let mut surfaced = Vec::new();
        for recommendation in available {
            if surfaced.len() >= policy.maximum_surface_count {
                break;
            }
            if recommendation.status != RecommendationStatus::Active {
                continue;
            }
            let eligible = self
                .last_surfaced_at_unix_ms
                .get(&recommendation.semantic_identity)
                .is_none_or(|last| now_unix_ms >= last.saturating_add(policy.cooldown_ms));
            if !eligible {
                continue;
            }
            self.last_surfaced_at_unix_ms
                .insert(recommendation.semantic_identity.clone(), now_unix_ms);
            surfaced.push(recommendation.clone());
        }
        self.prune_surface_history();
        surfaced
    }

    fn prune_surface_history(&mut self) {
        if self.last_surfaced_at_unix_ms.len() <= MAX_RECOMMENDATIONS {
            return;
        }
        let mut entries = self
            .last_surfaced_at_unix_ms
            .iter()
            .map(|(identity, at)| (identity.clone(), *at))
            .collect::<Vec<_>>();
        entries.sort_by_key(|(identity, at)| (*at, identity.clone()));
        let remove = entries.len().saturating_sub(MAX_RECOMMENDATIONS);
        for (identity, _) in entries.into_iter().take(remove) {
            self.last_surfaced_at_unix_ms.remove(&identity);
        }
    }

    fn prune_recommendations(&mut self) -> Result<(), String> {
        if self.recommendations.len() <= MAX_RECOMMENDATIONS {
            return Ok(());
        }
        let mut terminal = self
            .recommendations
            .values()
            .filter(|recommendation| recommendation.status.is_terminal())
            .map(|recommendation| {
                (
                    recommendation.updated_at_unix_ms,
                    recommendation.id.to_string(),
                )
            })
            .collect::<Vec<_>>();
        terminal.sort();
        let required = self
            .recommendations
            .len()
            .saturating_sub(MAX_RECOMMENDATIONS);
        if terminal.len() < required {
            return Err(
                "Recommendation capacity is exhausted by non-terminal recommendations".into(),
            );
        }
        for (_, id) in terminal.into_iter().take(required) {
            self.recommendations.remove(&id);
        }
        Ok(())
    }

    fn prune_histories(&mut self) {
        truncate_oldest(&mut self.evaluations, MAX_RECOMMENDATION_EVALUATIONS);
        truncate_oldest(&mut self.suppressions, MAX_RECOMMENDATION_SUPPRESSIONS);
        truncate_oldest(&mut self.successors, MAX_RECOMMENDATION_SUCCESSORS);
        self.prune_surface_history();
    }
}

#[derive(Clone)]
struct PreparedCandidate {
    candidate: RecommendationCandidate,
    semantic_identity: String,
    rank_basis_points: u16,
    requires_approval: bool,
    expired: bool,
}

impl PreparedCandidate {
    fn new(
        candidate: RecommendationCandidate,
        registry: &ToolRegistry,
        now_unix_ms: u64,
    ) -> Result<Self, String> {
        candidate.validate()?;
        if candidate.created_at_unix_ms > now_unix_ms {
            return Err("Recommendation candidate creation time is in the future".into());
        }
        if candidate.is_expired_at(now_unix_ms) {
            return Ok(Self {
                semantic_identity: candidate.semantic_identity()?,
                rank_basis_points: 0,
                requires_approval: false,
                expired: true,
                candidate,
            });
        }
        let requires_approval = if let Some(action) = &candidate.proposed_action {
            registry.validate_input(&action.tool_id, &action.arguments)?;
            registry_requires_approval(registry.require_available(&action.tool_id)?)
        } else {
            false
        };
        Ok(Self {
            semantic_identity: candidate.semantic_identity()?,
            rank_basis_points: candidate.rank_basis_points()?,
            requires_approval,
            expired: false,
            candidate,
        })
    }
}

#[derive(Clone, Copy)]
enum MatchKind {
    Semantic,
    Paraphrase,
}

fn prepared_candidate_order(
    left: &PreparedCandidate,
    right: &PreparedCandidate,
) -> std::cmp::Ordering {
    Reverse(left.rank_basis_points)
        .cmp(&Reverse(right.rank_basis_points))
        .then_with(|| {
            Reverse(urgency_score(left.candidate.urgency))
                .cmp(&Reverse(urgency_score(right.candidate.urgency)))
        })
        .then_with(|| {
            Reverse(confidence_score(left.candidate.confidence))
                .cmp(&Reverse(confidence_score(right.candidate.confidence)))
        })
        .then_with(|| {
            Reverse(left.candidate.created_at_unix_ms)
                .cmp(&Reverse(right.candidate.created_at_unix_ms))
        })
        .then_with(|| left.candidate.id.as_str().cmp(right.candidate.id.as_str()))
}

fn recommendation_order(left: &Recommendation, right: &Recommendation) -> std::cmp::Ordering {
    Reverse(left.rank_basis_points)
        .cmp(&Reverse(right.rank_basis_points))
        .then_with(|| {
            Reverse(urgency_score(left.urgency)).cmp(&Reverse(urgency_score(right.urgency)))
        })
        .then_with(|| {
            Reverse(confidence_score(left.confidence))
                .cmp(&Reverse(confidence_score(right.confidence)))
        })
        .then_with(|| Reverse(left.created_at_unix_ms).cmp(&Reverse(right.created_at_unix_ms)))
        .then_with(|| left.id.as_str().cmp(right.id.as_str()))
}

fn registry_requires_approval(descriptor: &ToolDescriptor) -> bool {
    match descriptor.approval_requirement {
        ApprovalRequirement::Never => false,
        ApprovalRequirement::Always => true,
        ApprovalRequirement::ConsequenceBased => matches!(
            descriptor.risk,
            ToolRisk::Medium | ToolRisk::High | ToolRisk::Critical
        ),
    }
}

fn goal_completion_is_verified(goal: &GoalExecutionState) -> bool {
    if goal.status != GoalStatus::Completed
        || goal.completed_at_unix_ms.is_none()
        || goal.success_criteria.is_empty()
        || goal.evidence.is_empty()
    {
        return false;
    }
    if goal
        .evidence
        .iter()
        .any(|evidence| evidence.goal_id != goal.id || evidence.validate().is_err())
    {
        return false;
    }
    goal.success_criteria.iter().all(|criterion| {
        goal.evidence.iter().any(|evidence| {
            evidence.verdict == EvidenceVerdict::Verified && evidence.satisfies(criterion)
        })
    })
}

fn suppression_disposition(status: RecommendationStatus) -> Option<SuppressionDisposition> {
    match status {
        RecommendationStatus::Rejected => Some(SuppressionDisposition::Rejected),
        RecommendationStatus::Dismissed => Some(SuppressionDisposition::Dismissed),
        RecommendationStatus::Ignored => Some(SuppressionDisposition::Ignored),
        RecommendationStatus::Expired => Some(SuppressionDisposition::Expired),
        RecommendationStatus::Completed => Some(SuppressionDisposition::Completed),
        _ => None,
    }
}

fn is_paraphrase(candidate: &RecommendationCandidate, existing: &Recommendation) -> bool {
    if candidate.category != existing.category || !actions_equivalent(candidate, existing) {
        return false;
    }
    let candidate_subject = normalize_words(&candidate.subject_key);
    let existing_subject = normalize_words(&existing.subject_key);
    if candidate_subject == existing_subject {
        return true;
    }
    let candidate_tokens = similarity_tokens(
        [
            candidate.subject_key.as_str(),
            candidate.title.as_str(),
            candidate.summary.as_str(),
        ]
        .join(" "),
    );
    let existing_tokens = similarity_tokens(
        [
            existing.subject_key.as_str(),
            existing.title.as_str(),
            existing.summary.as_str(),
        ]
        .join(" "),
    );
    token_similarity_basis_points(&candidate_tokens, &existing_tokens)
        >= PARAPHRASE_SIMILARITY_BASIS_POINTS
}

fn actions_equivalent(candidate: &RecommendationCandidate, existing: &Recommendation) -> bool {
    match (&candidate.proposed_action, &existing.proposed_action) {
        (Some(left), Some(right)) => {
            left.tool_id.eq_ignore_ascii_case(&right.tool_id) && left.arguments == right.arguments
        }
        (None, None) => true,
        _ => false,
    }
}

fn candidate_material_key(candidate: &RecommendationCandidate) -> String {
    stable_material_key(
        candidate.claim_basis,
        candidate_evidence_material(candidate),
    )
}

fn recommendation_material_key(recommendation: &Recommendation) -> String {
    stable_material_key(
        recommendation.claim_basis,
        recommendation_evidence_material(recommendation),
    )
}

fn candidate_evidence_material(candidate: &RecommendationCandidate) -> Vec<String> {
    let mut fingerprints = candidate
        .evidence
        .iter()
        .map(|evidence| normalize_words(&evidence.material_fingerprint))
        .collect::<Vec<_>>();
    fingerprints.sort();
    fingerprints
}

fn recommendation_evidence_material(recommendation: &Recommendation) -> Vec<String> {
    let mut fingerprints = recommendation
        .evidence
        .iter()
        .map(|evidence| normalize_words(&evidence.material_fingerprint))
        .collect::<Vec<_>>();
    fingerprints.sort();
    fingerprints
}

fn stable_material_key(
    claim_basis: eevee_actions::RecommendationClaimBasis,
    evidence: Vec<String>,
) -> String {
    let material = format!("{claim_basis:?}|{}", evidence.join("|"));
    format!(
        "rec-service-material-v1-{}",
        stable_fingerprint(material.as_bytes())
    )
}

fn similarity_tokens(value: String) -> BTreeSet<String> {
    const STOP_WORDS: &[&str] = &[
        "about", "after", "again", "also", "and", "are", "before", "check", "for", "from", "has",
        "have", "into", "its", "now", "of", "on", "run", "should", "that", "the", "this", "to",
        "verify", "with",
    ];
    normalize_words(&value)
        .split_whitespace()
        .filter(|word| word.len() >= 3 && !STOP_WORDS.contains(word))
        .take(MAX_SIMILARITY_TOKENS)
        .map(str::to_owned)
        .collect()
}

fn token_similarity_basis_points(left: &BTreeSet<String>, right: &BTreeSet<String>) -> usize {
    let denominator = left.len().min(right.len());
    if denominator == 0 {
        return 0;
    }
    left.intersection(right).count() * 10_000 / denominator
}

fn normalize_words(value: &str) -> String {
    value
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() {
                character.to_ascii_lowercase()
            } else {
                ' '
            }
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn stable_fingerprint(value: &[u8]) -> String {
    fn fnv1a(value: &[u8], offset: u64) -> u64 {
        value.iter().fold(offset, |hash, byte| {
            (hash ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01B3)
        })
    }
    let first = fnv1a(value, 0xCBF2_9CE4_8422_2325);
    let second = fnv1a(value, 0x8422_2325_CBF2_9CE4);
    format!("{first:016x}{second:016x}")
}

fn urgency_score(urgency: RecommendationUrgency) -> u16 {
    urgency.score_basis_points()
}

fn confidence_score(confidence: RecommendationConfidence) -> u16 {
    confidence.score_basis_points()
}

fn current_schema_version() -> u16 {
    RECOMMENDATION_SERVICE_SCHEMA_VERSION
}

fn truncate_oldest<T>(values: &mut Vec<T>, maximum: usize) {
    let remove = values.len().saturating_sub(maximum);
    if remove > 0 {
        values.drain(..remove);
    }
}

fn validate_identifier(label: &str, value: &str) -> Result<(), String> {
    if value.is_empty()
        || value.len() > 200
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b':'))
    {
        return Err(format!("{label} must be a bounded ASCII identifier"));
    }
    Ok(())
}

fn validate_unique_identifiers(label: &str, values: &[String]) -> Result<(), String> {
    let mut unique = BTreeSet::new();
    for value in values {
        validate_identifier(label, value)?;
        if !unique.insert(value) {
            return Err(format!("{label} identifiers must be unique"));
        }
    }
    Ok(())
}

fn validate_timestamp(label: &str, value: u64) -> Result<(), String> {
    if value == 0 {
        Err(format!("{label} requires a timestamp"))
    } else {
        Ok(())
    }
}

fn validate_automatic_material_identity(
    source_id: &str,
    material_fingerprint: &str,
) -> Result<(), String> {
    validate_identifier("Automatic recommendation material source", source_id)?;
    let fingerprint = material_fingerprint.trim();
    if fingerprint.is_empty()
        || fingerprint.chars().count() > 256
        || fingerprint.chars().any(char::is_control)
    {
        return Err(
            "Automatic recommendation material fingerprint must be 1 to 256 printable characters"
                .into(),
        );
    }
    Ok(())
}

fn validate_reason(reason: &str) -> Result<(), String> {
    let trimmed = reason.trim();
    if trimmed.is_empty() {
        return Err("Recommendation evaluation reason cannot be empty".into());
    }
    if reason.chars().count() > MAX_EVALUATION_REASON_CHARS || reason.chars().any(char::is_control)
    {
        return Err(format!(
            "Recommendation evaluation reason must be at most {MAX_EVALUATION_REASON_CHARS} printable characters"
        ));
    }
    Ok(())
}

fn validate_optional_reason(reason: Option<&str>) -> Result<(), String> {
    if let Some(reason) = reason {
        validate_reason(reason)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use eevee_actions::{
        AttemptId, CriterionId, EvidenceBasis, EvidenceConfidence, EvidenceExpectation, EvidenceId,
        EvidenceKind, EvidenceRecord, EvidenceReference, EvidenceSource, EvidenceValue,
        EvidenceVerificationResult, RecommendationActionIntent, RecommendationCategory,
        RecommendationClaimBasis, RecommendationDomain, RecommendationEvidence, RecommendationId,
        RecommendationRankingSignals, SuccessCriterion, ToolAvailability, VerifierReference,
    };
    use serde_json::{Value, json};

    fn evidence(id: &str, fingerprint: &str) -> RecommendationEvidence {
        RecommendationEvidence {
            id: EvidenceId::new(id).unwrap(),
            source: EvidenceSource::Runtime {
                component: "recommendation-tests".into(),
                snapshot_id: format!("snapshot-{id}"),
            },
            summary: "The runtime state was observed and independently verified.".into(),
            observed_at_unix_ms: 1_000,
            verdict: EvidenceVerdict::Verified,
            basis: EvidenceBasis::Direct,
            confidence: EvidenceConfidence {
                basis_points: 9_500,
                rationale: "Direct runtime evidence".into(),
            },
            claim_basis: RecommendationClaimBasis::Observation,
            causal_method: None,
            metric_comparison: None,
            material_fingerprint: fingerprint.into(),
            references: vec![EvidenceReference::Log {
                source: "runtime".into(),
                locator: format!("run-{id}"),
            }],
        }
    }

    fn action(tool_id: &str, arguments: Value) -> RecommendationActionIntent {
        RecommendationActionIntent {
            tool_id: tool_id.into(),
            arguments,
            exact_scope: "Eevee runtime health".into(),
            consequence: "Reads current runtime state without changing it.".into(),
        }
    }

    fn candidate(id: &str, subject: &str, fingerprint: &str) -> RecommendationCandidate {
        RecommendationCandidate {
            id: RecommendationId::new(id).unwrap(),
            subject_key: subject.into(),
            title: "Inspect Eevee runtime health".into(),
            summary: "Check the current Eevee runtime health before continuing.".into(),
            rationale: "A fresh verified runtime snapshot would reduce uncertainty.".into(),
            evidence: vec![evidence(&format!("{id}-evidence"), fingerprint)],
            confidence: RecommendationConfidence::High,
            urgency: RecommendationUrgency::High,
            category: RecommendationCategory::NextAction,
            domain: RecommendationDomain::General,
            claim_basis: RecommendationClaimBasis::Observation,
            expected_benefit: Some("Confirms whether the execution substrate is ready.".into()),
            risk: Some("The read-only inspection may reveal a blocker.".into()),
            proposed_action: Some(action("eevee.runtime.inspect", json!({}))),
            ranking: RecommendationRankingSignals {
                relevance_basis_points: 9_000,
                expected_benefit_basis_points: 8_000,
                estimated_cost_basis_points: 500,
            },
            created_at_unix_ms: 1_000,
            expires_at_unix_ms: Some(100_000),
        }
    }

    fn evaluate_one(
        service: &mut RecommendationService,
        candidate: RecommendationCandidate,
        now: u64,
    ) -> RecommendationEvaluationResult {
        service
            .evaluate_candidates(vec![candidate], &ToolRegistry::eevee_defaults(), now)
            .unwrap()
    }

    #[test]
    fn default_state_is_versioned_and_chief_of_staff() {
        let service = RecommendationService::default();
        assert_eq!(
            service.schema_version(),
            RECOMMENDATION_SERVICE_SCHEMA_VERSION
        );
        assert_eq!(service.proactivity(), ProactivityLevel::ChiefOfStaff);
        assert!(service.should_evaluate_material_changes_automatically());
        service.validate_durable_state().unwrap();
    }

    #[test]
    fn automatic_material_evaluation_runs_once_per_durable_fingerprint() {
        let mut service = RecommendationService::default();
        assert!(
            service
                .should_evaluate_automatic_material_change(
                    "project-health",
                    "sha256:aaaaaaaaaaaaaaaa"
                )
                .unwrap()
        );
        service
            .record_automatic_material_evaluation("project-health", "sha256:aaaaaaaaaaaaaaaa")
            .unwrap();
        assert!(
            !service
                .should_evaluate_automatic_material_change(
                    "project-health",
                    "sha256:aaaaaaaaaaaaaaaa"
                )
                .unwrap()
        );
        assert!(
            service
                .should_evaluate_automatic_material_change(
                    "project-health",
                    "sha256:bbbbbbbbbbbbbbbb"
                )
                .unwrap()
        );

        let restored =
            RecommendationService::from_durable_json(&service.to_durable_json().unwrap()).unwrap();
        assert!(
            !restored
                .should_evaluate_automatic_material_change(
                    "project-health",
                    "sha256:aaaaaaaaaaaaaaaa"
                )
                .unwrap()
        );
    }

    #[test]
    fn disabled_proactivity_suppresses_automatic_material_evaluation() {
        let mut service = RecommendationService::default();
        service.set_proactivity(ProactivityLevel::Reactive);
        assert!(
            !service
                .should_evaluate_automatic_material_change("project-health", "sha256:material")
                .unwrap()
        );
    }

    #[test]
    fn durable_round_trip_preserves_evaluations_and_suppression() {
        let mut service = RecommendationService::default();
        evaluate_one(
            &mut service,
            candidate("recommendation-1", "runtime.health", "digest-a"),
            2_000,
        );
        service
            .reject("recommendation-1", "owner", "Not useful right now", 2_100)
            .unwrap();

        let encoded = service.to_durable_json().unwrap();
        let restored = RecommendationService::from_durable_json(&encoded).unwrap();
        assert_eq!(restored, service);
        assert_eq!(restored.proactivity(), ProactivityLevel::ChiefOfStaff);
        assert_eq!(restored.suppressions().len(), 1);
    }

    #[test]
    fn unsupported_durable_version_fails_closed() {
        let mut value = serde_json::to_value(RecommendationService::default()).unwrap();
        value["schema_version"] = json!(RECOMMENDATION_SERVICE_SCHEMA_VERSION + 1);
        let error = RecommendationService::from_durable_json(&value.to_string()).unwrap_err();
        assert!(error.contains("Unsupported recommendation service schema version"));
    }

    #[test]
    fn invalid_or_evidence_free_candidates_record_evaluation_failure_atomically() {
        let mut service = RecommendationService::default();
        let mut invalid = candidate("recommendation-1", "runtime.health", "digest-a");
        invalid.evidence.clear();
        let result = evaluate_one(&mut service, invalid, 2_000);

        assert_eq!(
            result.evaluation.outcome,
            RecommendationEvaluationOutcome::EvaluationFailed
        );
        assert!(service.recommendations().next().is_none());
        assert!(
            result
                .evaluation
                .reason
                .unwrap()
                .contains("supporting evidence")
        );
    }

    #[test]
    fn registry_rejects_unknown_unavailable_and_invalid_typed_actions() {
        let mut service = RecommendationService::default();
        let mut unknown = candidate("recommendation-1", "runtime.health", "digest-a");
        unknown.proposed_action = Some(action("model.supplied.tool", json!({})));
        let result = evaluate_one(&mut service, unknown, 2_000);
        assert_eq!(
            result.evaluation.outcome,
            RecommendationEvaluationOutcome::EvaluationFailed
        );
        assert!(result.evaluation.reason.unwrap().contains("not registered"));

        let mut unavailable = candidate("recommendation-2", "analytics", "digest-b");
        // Genuinely unavailable — registered with no executor. This was
        // `eevee.rankforge.channel_report` until Ada was reconnected and it
        // gained one; a fixture has to still be in the state its assertion
        // describes.
        unavailable.proposed_action = Some(action("eevee.desktop.navigate", json!({})));
        let result = evaluate_one(&mut service, unavailable, 2_100);
        assert!(result.evaluation.reason.unwrap().contains("unavailable"));

        let mut invalid_input = candidate("recommendation-3", "application", "digest-c");
        invalid_input.proposed_action =
            Some(action("eevee.application.open", json!({"shell":"rm"})));
        let result = evaluate_one(&mut service, invalid_input, 2_200);
        assert!(result.evaluation.reason.unwrap().contains("input."));
        assert!(service.recommendations().next().is_none());
    }

    #[test]
    fn approval_is_resolved_from_registry_not_candidate_copy() {
        let mut service = RecommendationService::default();
        let registry = ToolRegistry::eevee_defaults();
        let safe = service
            .evaluate_candidates(
                vec![candidate(
                    "recommendation-safe",
                    "runtime.health",
                    "digest-a",
                )],
                &registry,
                2_000,
            )
            .unwrap();
        assert_eq!(
            safe.evaluation.outcome,
            RecommendationEvaluationOutcome::RecommendationsAvailable
        );
        assert!(
            !service
                .recommendation("recommendation-safe")
                .unwrap()
                .requires_approval
        );

        let mut registry = ToolRegistry::eevee_defaults();
        let mut descriptor = registry
            .descriptor("eevee.goal.write_artifact")
            .unwrap()
            .clone();
        descriptor.id = "test.always.approved".into();
        descriptor.name = "test__always_approved".into();
        // Pinned explicitly: the donor descriptor is approval-free under the
        // owner's rule, and this test is about registry resolution, not about
        // which tools happen to sit on the confirm set today.
        descriptor.approval_requirement = eevee_actions::ApprovalRequirement::Always;
        descriptor.input_schema = json!({
            "type":"object",
            "properties":{"value":{"type":"string"}},
            "required":["value"],
            "additionalProperties":false
        });
        registry.register(descriptor).unwrap();
        let mut consequential = candidate("recommendation-risky", "write.output", "digest-b");
        consequential.proposed_action =
            Some(action("test.always.approved", json!({"value":"safe"})));
        service
            .evaluate_candidates(vec![consequential], &registry, 2_100)
            .unwrap();
        assert!(
            service
                .recommendation("recommendation-risky")
                .unwrap()
                .requires_approval
        );
    }

    #[test]
    fn model_supplied_security_metadata_is_rejected_before_service_entry() {
        let mut value =
            serde_json::to_value(candidate("recommendation-1", "runtime.health", "digest-a"))
                .unwrap();
        value["proposed_action"]["approval_requirement"] = json!("never");
        value["proposed_action"]["risk"] = json!("read_only");
        assert!(serde_json::from_value::<RecommendationCandidate>(value).is_err());
    }

    #[test]
    fn deterministic_ranking_and_policy_limit_do_not_depend_on_input_order() {
        let mut first = RecommendationService::default();
        let mut second = RecommendationService::default();
        let mut high = candidate("recommendation-high", "runtime.high", "digest-high");
        high.ranking.relevance_basis_points = 10_000;
        high.category = RecommendationCategory::Risk;
        let mut medium = candidate("recommendation-medium", "runtime.medium", "digest-medium");
        medium.ranking.relevance_basis_points = 8_500;
        medium.category = RecommendationCategory::Opportunity;
        let mut low = candidate("recommendation-low", "runtime.low", "digest-low");
        low.ranking.relevance_basis_points = 7_000;
        low.category = RecommendationCategory::Reminder;

        first
            .evaluate_candidates(
                vec![low.clone(), high.clone(), medium.clone()],
                &ToolRegistry::eevee_defaults(),
                2_000,
            )
            .unwrap();
        second
            .evaluate_candidates(
                vec![medium, low, high],
                &ToolRegistry::eevee_defaults(),
                2_000,
            )
            .unwrap();
        let first_ids = first
            .ranked_available_at(2_001, 2)
            .into_iter()
            .map(|recommendation| recommendation.id.to_string())
            .collect::<Vec<_>>();
        let second_ids = second
            .ranked_available_at(2_001, 2)
            .into_iter()
            .map(|recommendation| recommendation.id.to_string())
            .collect::<Vec<_>>();
        assert_eq!(first_ids, second_ids);
        assert_eq!(
            first_ids,
            vec!["recommendation-high", "recommendation-medium"]
        );
    }

    #[test]
    fn exact_duplicates_and_paraphrases_are_suppressed() {
        let mut service = RecommendationService::default();
        let mut original = candidate("recommendation-1", "runtime.health", "digest-a");
        original.expires_at_unix_ms = Some(20_000_000);
        evaluate_one(&mut service, original.clone(), 2_000);

        let mut duplicate = original.clone();
        duplicate.id = RecommendationId::new("recommendation-2").unwrap();
        let duplicate_result = evaluate_one(&mut service, duplicate, 2_100);
        assert_eq!(
            duplicate_result.evaluation.dispositions[0].kind,
            CandidateDispositionKind::SuppressedDuplicate
        );

        let mut paraphrase = original;
        paraphrase.id = RecommendationId::new("recommendation-3").unwrap();
        paraphrase.subject_key = "eevee.runtime.status".into();
        paraphrase.title = "Check the health of Eevee's runtime".into();
        paraphrase.summary = "Inspect current runtime health before more work.".into();
        let paraphrase_result = evaluate_one(&mut service, paraphrase, 2_200);
        assert_eq!(
            paraphrase_result.evaluation.dispositions[0].kind,
            CandidateDispositionKind::SuppressedParaphrase
        );
        assert_eq!(service.recommendations().count(), 1);
    }

    #[test]
    fn unchanged_rejected_dismissed_and_ignored_recommendations_stay_suppressed_after_restart() {
        for (index, disposition) in ["reject", "dismiss", "ignore"].into_iter().enumerate() {
            let mut service = RecommendationService::default();
            let id = format!("recommendation-{index}");
            let original = candidate(&id, "runtime.health", "digest-a");
            evaluate_one(&mut service, original.clone(), 2_000);
            match disposition {
                "reject" => {
                    service.reject(&id, "owner", "No", 2_100).unwrap();
                }
                "dismiss" => {
                    service.dismiss(&id, "owner", "Later", 2_100).unwrap();
                }
                "ignore" => {
                    service.ignore(&id, "owner", "Not now", 2_100).unwrap();
                }
                _ => unreachable!(),
            }
            let mut restored =
                RecommendationService::from_durable_json(&service.to_durable_json().unwrap())
                    .unwrap();
            let mut repeated = original;
            repeated.id = RecommendationId::new(format!("recommendation-repeat-{index}")).unwrap();
            let result = evaluate_one(&mut restored, repeated, 50_000);
            assert!(matches!(
                result.evaluation.dispositions[0].kind,
                CandidateDispositionKind::SuppressedDuplicate
                    | CandidateDispositionKind::SuppressedParaphrase
            ));
            assert_eq!(restored.recommendations().count(), 1);
        }
    }

    #[test]
    fn material_successor_waits_for_cooldown_then_supersedes() {
        let mut service = RecommendationService::default();
        let mut original = candidate("recommendation-1", "runtime.health", "digest-a");
        original.expires_at_unix_ms = Some(20_000_000);
        evaluate_one(&mut service, original.clone(), 2_000);
        service
            .reject("recommendation-1", "owner", "Not now", 2_100)
            .unwrap();

        let mut changed = original.clone();
        changed.id = RecommendationId::new("recommendation-2").unwrap();
        changed.evidence[0].material_fingerprint = "digest-b".into();
        let cooldown = evaluate_one(&mut service, changed.clone(), 2_200);
        assert_eq!(
            cooldown.evaluation.dispositions[0].kind,
            CandidateDispositionKind::SuppressedCooldown
        );

        let after_cooldown = 2_100 + ProactivityLevel::ChiefOfStaff.policy().cooldown_ms;
        let activated = evaluate_one(&mut service, changed, after_cooldown);
        assert_eq!(
            activated.evaluation.dispositions[0].kind,
            CandidateDispositionKind::SupersededPredecessor
        );
        assert_eq!(service.successors().len(), 1);
        assert_eq!(service.successors()[0].predecessor_id, "recommendation-1");
        assert_eq!(service.successors()[0].successor_id, "recommendation-2");
    }

    #[test]
    fn changed_active_recommendation_is_superseded_immediately() {
        let mut service = RecommendationService::default();
        let original = candidate("recommendation-1", "runtime.health", "digest-a");
        evaluate_one(&mut service, original.clone(), 2_000);
        let mut changed = original;
        changed.id = RecommendationId::new("recommendation-2").unwrap();
        changed.evidence[0].material_fingerprint = "digest-b".into();
        let result = evaluate_one(&mut service, changed, 2_100);

        assert_eq!(
            result.evaluation.dispositions[0].kind,
            CandidateDispositionKind::SupersededPredecessor
        );
        assert_eq!(
            service.recommendation("recommendation-1").unwrap().status,
            RecommendationStatus::Superseded
        );
        assert_eq!(
            service.recommendation("recommendation-2").unwrap().status,
            RecommendationStatus::Active
        );
    }

    #[test]
    fn expiration_is_enforced_for_lists_and_dispositions() {
        let mut service = RecommendationService::default();
        let mut expiring = candidate("recommendation-1", "runtime.health", "digest-a");
        expiring.expires_at_unix_ms = Some(2_100);
        evaluate_one(&mut service, expiring, 2_000);
        assert_eq!(service.ranked_available_at(2_099, 10).len(), 1);
        assert!(service.ranked_available_at(2_100, 10).is_empty());

        let expired = service.expire_due(2_100).unwrap();
        assert_eq!(expired, vec!["recommendation-1"]);
        assert_eq!(
            service.recommendation("recommendation-1").unwrap().status,
            RecommendationStatus::Expired
        );
        assert!(
            service
                .accept("recommendation-1", "owner", "Too late", 2_101)
                .is_err()
        );
    }

    #[test]
    fn surface_cooldown_and_history_are_bounded() {
        let mut service = RecommendationService::default();
        let result = evaluate_one(
            &mut service,
            candidate("recommendation-1", "runtime.health", "digest-a"),
            2_000,
        );
        assert_eq!(result.surfaced.len(), 1);

        let duplicate = candidate("recommendation-2", "runtime.health", "digest-a");
        let result = evaluate_one(&mut service, duplicate, 2_100);
        assert!(result.surfaced.is_empty());

        for index in 0..(MAX_RECOMMENDATION_EVALUATIONS + 10) {
            service
                .record_insufficient_data(
                    format!("No verified source was available for evaluation {index}"),
                    3_000 + index as u64,
                )
                .unwrap();
        }
        assert_eq!(service.evaluations().len(), MAX_RECOMMENDATION_EVALUATIONS);
        service.validate_durable_state().unwrap();
    }

    #[test]
    fn honest_empty_insufficient_and_failed_outcomes_never_invent_recommendations() {
        let mut service = RecommendationService::default();
        let empty = service
            .evaluate_candidates(Vec::new(), &ToolRegistry::eevee_defaults(), 2_000)
            .unwrap();
        assert_eq!(
            empty.evaluation.outcome,
            RecommendationEvaluationOutcome::NoMeaningfulRecommendation
        );
        let insufficient = service
            .record_insufficient_data("Analytics credentials are unavailable", 2_100)
            .unwrap();
        assert_eq!(
            insufficient.evaluation.outcome,
            RecommendationEvaluationOutcome::InsufficientData
        );
        let failed = service
            .record_evaluation_failure("Analytics provider timed out", 2_200)
            .unwrap();
        assert_eq!(
            failed.evaluation.outcome,
            RecommendationEvaluationOutcome::EvaluationFailed
        );
        assert!(service.recommendations().next().is_none());
    }

    #[test]
    fn disposition_transitions_are_validated_and_atomic() {
        let mut service = RecommendationService::default();
        evaluate_one(
            &mut service,
            candidate("recommendation-1", "runtime.health", "digest-a"),
            2_000,
        );
        service
            .accept(
                "recommendation-1",
                "owner",
                "Proceed with the inspection",
                2_100,
            )
            .unwrap();
        let before = service.clone();
        assert!(
            service
                .reject("recommendation-1", "owner", "Changed mind", 2_200)
                .is_err()
        );
        assert_eq!(service, before);
    }

    #[test]
    fn accepted_typed_action_prepares_registry_validated_goal_request() {
        let mut service = RecommendationService::default();
        evaluate_one(
            &mut service,
            candidate("recommendation-1", "runtime.health", "digest-a"),
            2_000,
        );
        service
            .accept(
                "recommendation-1",
                "owner",
                "Run the safe inspection",
                2_100,
            )
            .unwrap();
        let request = service
            .prepare_registered_goal_request(
                "recommendation-1",
                &ToolRegistry::eevee_defaults(),
                2_200,
            )
            .unwrap();
        assert_eq!(request.tool_id, "eevee.runtime.inspect");
        assert_eq!(request.arguments, json!({}));
        assert_eq!(
            request.context_fingerprint.as_deref(),
            Some(
                service
                    .recommendation("recommendation-1")
                    .unwrap()
                    .material_identity
                    .as_str()
            )
        );
    }

    #[test]
    fn goal_preparation_rechecks_registry_availability_and_policy() {
        let mut service = RecommendationService::default();
        evaluate_one(
            &mut service,
            candidate("recommendation-1", "runtime.health", "digest-a"),
            2_000,
        );
        service
            .accept("recommendation-1", "owner", "Proceed", 2_100)
            .unwrap();
        let mut registry = ToolRegistry::eevee_defaults();
        registry
            .set_availability(
                "eevee.runtime.inspect",
                ToolAvailability::Unavailable {
                    reason: "runtime stopped".into(),
                },
            )
            .unwrap();
        assert!(
            service
                .prepare_registered_goal_request("recommendation-1", &registry, 2_200)
                .unwrap_err()
                .contains("unavailable")
        );
    }

    #[test]
    fn recommendation_links_exactly_one_goal() {
        let mut service = RecommendationService::default();
        evaluate_one(
            &mut service,
            candidate("recommendation-1", "runtime.health", "digest-a"),
            2_000,
        );
        service
            .accept("recommendation-1", "owner", "Proceed", 2_100)
            .unwrap();
        let goal = GoalId::new("goal-1").unwrap();
        service
            .link_execution_goal("recommendation-1", &goal, 2_200)
            .unwrap();
        assert!(
            service
                .link_execution_goal("recommendation-1", &GoalId::new("goal-2").unwrap(), 2_300)
                .unwrap_err()
                .contains("only once")
        );
        assert_eq!(
            service
                .recommendation("recommendation-1")
                .unwrap()
                .execution_goal_id
                .as_deref(),
            Some("goal-1")
        );
    }

    fn criterion() -> SuccessCriterion {
        SuccessCriterion {
            id: CriterionId::new("goal-result-verified").unwrap(),
            description: "Runtime inspection is verified".into(),
            evidence_kind: EvidenceKind::RuntimeState,
            verifier: VerifierReference {
                id: "runtime-state".into(),
                version: "1".into(),
            },
            expectation: EvidenceExpectation::PredicatePassed {
                check_id: "runtime_ready".into(),
            },
        }
    }

    fn goal(status: GoalStatus, verified: bool) -> GoalExecutionState {
        let goal_id = GoalId::new("goal-1").unwrap();
        let criterion = criterion();
        let evidence = EvidenceRecord {
            id: EvidenceId::new("goal-evidence-1").unwrap(),
            goal_id: goal_id.clone(),
            step_id: Some(eevee_actions::StepId::new("goal-1.step-1").unwrap()),
            attempt_id: Some(AttemptId::new("goal-1.attempt-1").unwrap()),
            criterion_id: criterion.id.clone(),
            evidence_kind: criterion.evidence_kind.clone(),
            verifier: criterion.verifier.clone(),
            source: EvidenceSource::Runtime {
                component: "runtime".into(),
                snapshot_id: "snapshot-1".into(),
            },
            value: EvidenceValue::Predicate {
                check_id: "runtime_ready".into(),
                passed: verified,
            },
            basis: EvidenceBasis::Direct,
            confidence: EvidenceConfidence {
                basis_points: 10_000,
                rationale: "Direct runtime state".into(),
            },
            references: vec![EvidenceReference::Log {
                source: "runtime".into(),
                locator: "snapshot-1".into(),
            }],
            observed_tool_result_summary: "Runtime status was inspected".into(),
            verdict: if verified {
                EvidenceVerdict::Verified
            } else {
                EvidenceVerdict::Unverified
            },
            verification_result: EvidenceVerificationResult {
                verdict: if verified {
                    EvidenceVerdict::Verified
                } else {
                    EvidenceVerdict::Unverified
                },
                checked_at_unix_ms: 2_300,
                summary: "Runtime verification result".into(),
            },
            recorded_at_unix_ms: 2_300,
            rejection_reason: None,
        };
        GoalExecutionState {
            schema_version: GOAL_EXECUTION_SCHEMA_VERSION,
            id: goal_id,
            owner_request: "Inspect runtime".into(),
            objective: "Inspect Eevee runtime health".into(),
            owner: "owner".into(),
            correlation_id: "goal-1.correlation".into(),
            status,
            attempts: 1,
            max_attempts: 1,
            plan: None,
            execution_attempts: Vec::new(),
            failed_approaches: Vec::new(),
            blockers: Vec::new(),
            evidence: vec![evidence],
            success_criteria: vec![criterion],
            next_action: None,
            created_at_unix_ms: 2_000,
            updated_at_unix_ms: 2_300,
            completed_at_unix_ms: (status == GoalStatus::Completed).then_some(2_300),
            interruption_reason: None,
            paused_from_status: None,
            cancellation_reason: None,
        }
    }

    fn executing_service() -> RecommendationService {
        let mut service = RecommendationService::default();
        evaluate_one(
            &mut service,
            candidate("recommendation-1", "runtime.health", "digest-a"),
            2_000,
        );
        service
            .accept("recommendation-1", "owner", "Proceed", 2_100)
            .unwrap();
        service
            .link_execution_goal("recommendation-1", &GoalId::new("goal-1").unwrap(), 2_200)
            .unwrap();
        service
    }

    #[test]
    fn verified_completed_goal_with_evidence_completes_recommendation() {
        let mut service = executing_service();
        let outcome = service
            .sync_linked_goal(
                "recommendation-1",
                &goal(GoalStatus::Completed, true),
                2_400,
            )
            .unwrap();
        assert_eq!(outcome, RecommendationGoalSync::Completed);
        assert_eq!(
            service.recommendation("recommendation-1").unwrap().status,
            RecommendationStatus::Completed
        );
    }

    #[test]
    fn blocked_failed_and_unverified_goals_cannot_complete_recommendation() {
        for status in [
            GoalStatus::Blocked,
            GoalStatus::Failed,
            GoalStatus::Cancelled,
        ] {
            let mut service = executing_service();
            let outcome = service
                .sync_linked_goal("recommendation-1", &goal(status, false), 2_400)
                .unwrap();
            assert_eq!(outcome, RecommendationGoalSync::ActionBlocked);
            assert_ne!(
                service.recommendation("recommendation-1").unwrap().status,
                RecommendationStatus::Completed
            );
        }

        let mut service = executing_service();
        let outcome = service
            .sync_linked_goal(
                "recommendation-1",
                &goal(GoalStatus::Completed, false),
                2_400,
            )
            .unwrap();
        assert_eq!(outcome, RecommendationGoalSync::ActionBlocked);
        assert_eq!(
            service.recommendation("recommendation-1").unwrap().status,
            RecommendationStatus::ActionBlocked
        );
    }

    #[test]
    fn mismatched_goal_cannot_update_recommendation() {
        let mut service = executing_service();
        let mut other = goal(GoalStatus::Completed, true);
        other.id = GoalId::new("goal-other").unwrap();
        for evidence in &mut other.evidence {
            evidence.goal_id = other.id.clone();
        }
        let before = service.clone();
        assert!(
            service
                .sync_linked_goal("recommendation-1", &other, 2_400)
                .unwrap_err()
                .contains("does not match")
        );
        assert_eq!(service, before);
    }

    #[test]
    fn the_two_recommendation_schema_versions_do_not_drift() {
        // There are two constants with nearly the same name in two crates:
        // `eevee_actions::RECOMMENDATION_SCHEMA_VERSION` and this one. Only
        // THIS one guards persistence — `eevee_db` writes it and rejects a
        // mismatch at load — and the other is read by nothing at all.
        //
        // So bumping the wrong one changes nothing and looks like it did, and
        // bumping this one alone leaves the other reading stale. Nothing tied
        // them together; this does.
        assert_eq!(
            RECOMMENDATION_SERVICE_SCHEMA_VERSION,
            eevee_actions::RECOMMENDATION_SCHEMA_VERSION,
            "the recommendation schema versions have drifted — `eevee_db` guards \
             RECOMMENDATION_SERVICE_SCHEMA_VERSION, so bump both or neither"
        );
    }
}
