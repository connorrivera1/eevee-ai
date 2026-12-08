use crate::{
    EvidenceBasis, EvidenceConfidence, EvidenceId, EvidenceReference, EvidenceSource,
    EvidenceVerdict,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeSet;

/// The recommendation schema version, as this crate declares it.
///
/// # Read this before changing it
///
/// It is not the number that guards persistence. The version actually written
/// to and checked against sqlite is
/// `eevee_runtime::RECOMMENDATION_SERVICE_SCHEMA_VERSION` — a different
/// constant, in a different crate, under a similar name — used by
/// `eevee_db::save` and rejected on mismatch at load.
///
/// So bumping THIS one changes nothing about whether stored recommendations are
/// accepted, and bumping only that one leaves this reading stale. They are both
/// 1 today and nothing keeps them that way; the test below is what does.
pub const RECOMMENDATION_SCHEMA_VERSION: u16 = 1;

const MAX_IDENTIFIER_BYTES: usize = 160;
const MAX_TITLE_CHARS: usize = 240;
const MAX_SUMMARY_CHARS: usize = 2_000;
const MAX_RATIONALE_CHARS: usize = 4_000;
const MAX_BENEFIT_OR_RISK_CHARS: usize = 1_000;
const MAX_EVIDENCE_SUMMARY_CHARS: usize = 2_000;
const MAX_SCOPE_CHARS: usize = 2_048;
const MAX_CONSEQUENCE_CHARS: usize = 1_000;
const MAX_ACTION_ARGUMENT_BYTES: usize = 16 * 1024;
const MAX_EVIDENCE_PER_RECOMMENDATION: usize = 16;
const MAX_REFERENCES_PER_EVIDENCE: usize = 8;
const MAX_LIFECYCLE_EVENTS: usize = 64;
const MAX_METRIC_TEXT_CHARS: usize = 240;

#[derive(Clone, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(transparent)]
pub struct RecommendationId(String);

impl RecommendationId {
    pub fn new(value: impl Into<String>) -> Result<Self, String> {
        let value = value.into();
        validate_identifier("RecommendationId", &value)?;
        Ok(Self(value))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for RecommendationId {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RecommendationConfidence {
    Low,
    Medium,
    High,
}

impl RecommendationConfidence {
    pub const fn score_basis_points(self) -> u16 {
        match self {
            Self::Low => 3_333,
            Self::Medium => 6_667,
            Self::High => 10_000,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RecommendationUrgency {
    None,
    Low,
    Medium,
    High,
}

impl RecommendationUrgency {
    pub const fn score_basis_points(self) -> u16 {
        match self {
            Self::None => 0,
            Self::Low => 3_333,
            Self::Medium => 6_667,
            Self::High => 10_000,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RecommendationCategory {
    NextAction,
    Risk,
    Opportunity,
    Conflict,
    Optimization,
    Reminder,
    Anomaly,
    Strategy,
}

impl RecommendationCategory {
    const fn identity_label(self) -> &'static str {
        match self {
            Self::NextAction => "next_action",
            Self::Risk => "risk",
            Self::Opportunity => "opportunity",
            Self::Conflict => "conflict",
            Self::Optimization => "optimization",
            Self::Reminder => "reminder",
            Self::Anomaly => "anomaly",
            Self::Strategy => "strategy",
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RecommendationStatus {
    Candidate,
    Active,
    Accepted,
    Rejected,
    Dismissed,
    Executing,
    ActionBlocked,
    Completed,
    Ignored,
    Expired,
    Superseded,
}

impl RecommendationStatus {
    pub const fn is_terminal(self) -> bool {
        matches!(
            self,
            Self::Rejected
                | Self::Dismissed
                | Self::Completed
                | Self::Ignored
                | Self::Expired
                | Self::Superseded
        )
    }

    pub const fn can_transition_to(self, next: Self) -> bool {
        use RecommendationStatus as S;
        matches!(
            (self, next),
            (S::Candidate, S::Active | S::Rejected | S::Superseded)
                | (
                    S::Active,
                    S::Accepted
                        | S::Rejected
                        | S::Dismissed
                        | S::Ignored
                        | S::Expired
                        | S::Superseded
                )
                | (
                    S::Accepted,
                    S::Executing | S::Completed | S::Dismissed | S::Expired
                )
                | (S::Executing, S::ActionBlocked | S::Completed)
                | (
                    S::ActionBlocked,
                    S::Executing | S::Dismissed | S::Superseded
                )
        )
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ProactivityLevel {
    Reactive,
    Balanced,
    Proactive,
    #[default]
    ChiefOfStaff,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ProactivityPolicy {
    pub automatically_evaluate_material_changes: bool,
    pub automatically_surface: bool,
    pub minimum_rank_basis_points: u16,
    pub maximum_surface_count: usize,
    pub cooldown_ms: u64,
}

impl ProactivityLevel {
    pub const fn policy(self) -> ProactivityPolicy {
        match self {
            Self::Reactive => ProactivityPolicy {
                automatically_evaluate_material_changes: false,
                automatically_surface: false,
                minimum_rank_basis_points: 6_000,
                maximum_surface_count: 5,
                cooldown_ms: 0,
            },
            Self::Balanced => ProactivityPolicy {
                automatically_evaluate_material_changes: true,
                automatically_surface: true,
                minimum_rank_basis_points: 8_500,
                maximum_surface_count: 2,
                cooldown_ms: 12 * 60 * 60 * 1_000,
            },
            Self::Proactive => ProactivityPolicy {
                automatically_evaluate_material_changes: true,
                automatically_surface: true,
                minimum_rank_basis_points: 7_500,
                maximum_surface_count: 3,
                cooldown_ms: 6 * 60 * 60 * 1_000,
            },
            Self::ChiefOfStaff => ProactivityPolicy {
                automatically_evaluate_material_changes: true,
                automatically_surface: true,
                minimum_rank_basis_points: 7_000,
                maximum_surface_count: 5,
                cooldown_ms: 4 * 60 * 60 * 1_000,
            },
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RecommendationDomain {
    #[default]
    General,
    ApplicationAnalytics,
    YoutubeAnalytics,
    WebsiteAnalytics,
    BusinessMetrics,
}

impl RecommendationDomain {
    pub const fn requires_metric_comparison(self) -> bool {
        !matches!(self, Self::General)
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RecommendationClaimBasis {
    Observation,
    Inference,
    Correlation,
    Causal,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct MetricComparison {
    pub metric: String,
    pub current_value: String,
    pub baseline_value: String,
    pub unit: String,
    pub current_period_start_unix_ms: u64,
    pub current_period_end_unix_ms: u64,
    pub baseline_period_start_unix_ms: u64,
    pub baseline_period_end_unix_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sample_size: Option<u64>,
}

impl MetricComparison {
    pub fn validate(&self) -> Result<(), String> {
        validate_text("Metric name", &self.metric, MAX_METRIC_TEXT_CHARS)?;
        validate_text(
            "Metric current value",
            &self.current_value,
            MAX_METRIC_TEXT_CHARS,
        )?;
        validate_text(
            "Metric baseline value",
            &self.baseline_value,
            MAX_METRIC_TEXT_CHARS,
        )?;
        validate_text("Metric unit", &self.unit, MAX_METRIC_TEXT_CHARS)?;
        if self.current_period_start_unix_ms >= self.current_period_end_unix_ms {
            return Err("Metric current comparison period must have a positive duration".into());
        }
        if self.baseline_period_start_unix_ms >= self.baseline_period_end_unix_ms {
            return Err("Metric baseline comparison period must have a positive duration".into());
        }
        if self.sample_size == Some(0) {
            return Err("Metric sample size must be greater than zero when provided".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RecommendationEvidence {
    pub id: EvidenceId,
    pub source: EvidenceSource,
    pub summary: String,
    pub observed_at_unix_ms: u64,
    pub verdict: EvidenceVerdict,
    pub basis: EvidenceBasis,
    pub confidence: EvidenceConfidence,
    pub claim_basis: RecommendationClaimBasis,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub causal_method: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metric_comparison: Option<MetricComparison>,
    pub material_fingerprint: String,
    #[serde(default)]
    pub references: Vec<EvidenceReference>,
}

impl RecommendationEvidence {
    pub fn validate(&self) -> Result<(), String> {
        validate_identifier("Recommendation evidence id", self.id.as_str())?;
        validate_text(
            "Recommendation evidence summary",
            &self.summary,
            MAX_EVIDENCE_SUMMARY_CHARS,
        )?;
        if self.observed_at_unix_ms == 0 {
            return Err("Recommendation evidence requires an observation timestamp".into());
        }
        if self.verdict != EvidenceVerdict::Verified {
            return Err("Recommendation evidence must have a verified verdict".into());
        }
        if self.basis == EvidenceBasis::Unverified {
            return Err("Unverified evidence cannot support a recommendation".into());
        }
        self.confidence.validate()?;
        if self.confidence.basis_points == 0 {
            return Err("Recommendation evidence confidence must be greater than zero".into());
        }
        validate_identifier(
            "Recommendation evidence material fingerprint",
            &self.material_fingerprint,
        )?;
        if self.references.is_empty() {
            return Err("Recommendation evidence requires at least one concrete reference".into());
        }
        if self.references.len() > MAX_REFERENCES_PER_EVIDENCE {
            return Err(format!(
                "Recommendation evidence cannot contain more than {MAX_REFERENCES_PER_EVIDENCE} references"
            ));
        }
        for reference in &self.references {
            reference.validate()?;
            validate_evidence_reference_bounds(reference)?;
        }
        validate_evidence_source(&self.source)?;
        match (self.claim_basis, self.causal_method.as_deref()) {
            (RecommendationClaimBasis::Causal, Some(method)) => {
                validate_text("Causal evidence method", method, MAX_EVIDENCE_SUMMARY_CHARS)?;
                if self.basis != EvidenceBasis::Direct {
                    return Err("Causal evidence must be direct".into());
                }
            }
            (RecommendationClaimBasis::Causal, None) => {
                return Err("Causal evidence requires a documented causal method".into());
            }
            (_, Some(_)) => {
                return Err("Only causal evidence may include a causal method".into());
            }
            (_, None) => {}
        }
        if let Some(comparison) = &self.metric_comparison {
            comparison.validate()?;
        }
        Ok(())
    }
}

/// Model-proposed action intent. Security metadata is deliberately absent:
/// tool version, permissions, risk, approval, timeout, retry, verification,
/// audit, availability, and interruption policy must be resolved later from
/// the authoritative tool registry.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RecommendationActionIntent {
    pub tool_id: String,
    pub arguments: Value,
    pub exact_scope: String,
    pub consequence: String,
}

impl RecommendationActionIntent {
    pub fn validate(&self) -> Result<(), String> {
        validate_identifier("Recommendation action tool id", &self.tool_id)?;
        if !self.arguments.is_object() {
            return Err("Recommendation action arguments must be a typed JSON object".into());
        }
        let encoded = serde_json::to_vec(&self.arguments).map_err(|error| error.to_string())?;
        if encoded.len() > MAX_ACTION_ARGUMENT_BYTES {
            return Err(format!(
                "Recommendation action arguments cannot exceed {MAX_ACTION_ARGUMENT_BYTES} bytes"
            ));
        }
        validate_text(
            "Recommendation action exact scope",
            &self.exact_scope,
            MAX_SCOPE_CHARS,
        )?;
        validate_text(
            "Recommendation action consequence",
            &self.consequence,
            MAX_CONSEQUENCE_CHARS,
        )?;
        Ok(())
    }

    fn identity_material(&self) -> Result<String, String> {
        self.validate()?;
        Ok(format!(
            "{}|{}",
            normalize_identity_component(&self.tool_id),
            canonical_json(&self.arguments)?
        ))
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RecommendationRankingSignals {
    pub relevance_basis_points: u16,
    pub expected_benefit_basis_points: u16,
    pub estimated_cost_basis_points: u16,
}

impl RecommendationRankingSignals {
    pub fn validate(&self) -> Result<(), String> {
        for (label, value) in [
            ("Recommendation relevance", self.relevance_basis_points),
            (
                "Recommendation expected benefit",
                self.expected_benefit_basis_points,
            ),
            (
                "Recommendation estimated cost",
                self.estimated_cost_basis_points,
            ),
        ] {
            if value > 10_000 {
                return Err(format!("{label} cannot exceed 10,000 basis points"));
            }
        }
        Ok(())
    }

    pub fn rank_basis_points(
        &self,
        confidence: RecommendationConfidence,
        urgency: RecommendationUrgency,
    ) -> Result<u16, String> {
        self.validate()?;
        let inverse_cost = 10_000_u32.saturating_sub(u32::from(self.estimated_cost_basis_points));
        let weighted = u32::from(self.relevance_basis_points) * 35
            + u32::from(urgency.score_basis_points()) * 20
            + u32::from(confidence.score_basis_points()) * 20
            + u32::from(self.expected_benefit_basis_points) * 20
            + inverse_cost * 5;
        Ok((weighted / 100).min(10_000) as u16)
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RecommendationCandidate {
    pub id: RecommendationId,
    pub subject_key: String,
    pub title: String,
    pub summary: String,
    pub rationale: String,
    pub evidence: Vec<RecommendationEvidence>,
    pub confidence: RecommendationConfidence,
    pub urgency: RecommendationUrgency,
    pub category: RecommendationCategory,
    #[serde(default)]
    pub domain: RecommendationDomain,
    pub claim_basis: RecommendationClaimBasis,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_benefit: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub risk: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proposed_action: Option<RecommendationActionIntent>,
    pub ranking: RecommendationRankingSignals,
    pub created_at_unix_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at_unix_ms: Option<u64>,
}

impl RecommendationCandidate {
    pub fn validate(&self) -> Result<(), String> {
        validate_identifier("RecommendationId", self.id.as_str())?;
        validate_identifier("Recommendation subject key", &self.subject_key)?;
        validate_text("Recommendation title", &self.title, MAX_TITLE_CHARS)?;
        validate_text("Recommendation summary", &self.summary, MAX_SUMMARY_CHARS)?;
        validate_text(
            "Recommendation rationale",
            &self.rationale,
            MAX_RATIONALE_CHARS,
        )?;
        validate_optional_text(
            "Recommendation expected benefit",
            self.expected_benefit.as_deref(),
            MAX_BENEFIT_OR_RISK_CHARS,
        )?;
        validate_optional_text(
            "Recommendation risk",
            self.risk.as_deref(),
            MAX_BENEFIT_OR_RISK_CHARS,
        )?;
        if self.created_at_unix_ms == 0 {
            return Err("Recommendation requires a creation timestamp".into());
        }
        if self
            .expires_at_unix_ms
            .is_some_and(|expires| expires <= self.created_at_unix_ms)
        {
            return Err("Recommendation expiry must be later than creation".into());
        }
        if self.evidence.is_empty() {
            return Err("Every recommendation candidate requires supporting evidence".into());
        }
        if self.evidence.len() > MAX_EVIDENCE_PER_RECOMMENDATION {
            return Err(format!(
                "A recommendation cannot cite more than {MAX_EVIDENCE_PER_RECOMMENDATION} evidence records"
            ));
        }
        let mut evidence_ids = BTreeSet::new();
        for evidence in &self.evidence {
            evidence.validate()?;
            if !evidence_ids.insert(evidence.id.as_str()) {
                return Err("Recommendation evidence identifiers must be unique".into());
            }
        }
        if self.claim_basis == RecommendationClaimBasis::Causal
            && !self
                .evidence
                .iter()
                .any(|evidence| evidence.claim_basis == RecommendationClaimBasis::Causal)
        {
            return Err(
                "A causal recommendation requires direct evidence with a documented causal method"
                    .into(),
            );
        }
        if self.claim_basis != RecommendationClaimBasis::Causal {
            for (label, value) in [
                ("Recommendation title", self.title.as_str()),
                ("Recommendation summary", self.summary.as_str()),
                ("Recommendation rationale", self.rationale.as_str()),
            ] {
                if contains_unqualified_causal_language(value) {
                    return Err(format!(
                        "{label} cannot claim causation without direct causal evidence"
                    ));
                }
            }
        }
        if self.domain.requires_metric_comparison()
            && !self
                .evidence
                .iter()
                .any(|evidence| evidence.metric_comparison.is_some())
        {
            return Err(
                "Analytics recommendations require an underlying metric and comparison period"
                    .into(),
            );
        }
        if let Some(action) = &self.proposed_action {
            action.validate()?;
        }
        self.ranking.validate()?;
        Ok(())
    }

    pub fn is_expired_at(&self, now_unix_ms: u64) -> bool {
        self.expires_at_unix_ms
            .is_some_and(|expires| now_unix_ms >= expires)
    }

    pub fn rank_basis_points(&self) -> Result<u16, String> {
        self.validate()?;
        self.ranking
            .rank_basis_points(self.confidence, self.urgency)
    }

    pub fn semantic_identity(&self) -> Result<String, String> {
        self.validate()?;
        let action = self
            .proposed_action
            .as_ref()
            .map(RecommendationActionIntent::identity_material)
            .transpose()?
            .unwrap_or_else(|| "no_action".into());
        let material = format!(
            "recommendation-semantic/v1|{}|{}|{}",
            self.category.identity_label(),
            normalize_identity_component(&self.subject_key),
            action
        );
        Ok(format!(
            "rec-semantic-v1-{}",
            stable_fingerprint(material.as_bytes())
        ))
    }

    pub fn material_identity(&self) -> Result<String, String> {
        self.validate()?;
        let mut evidence: Vec<_> = self
            .evidence
            .iter()
            .map(|evidence| {
                format!(
                    "{}={}",
                    evidence.id,
                    normalize_identity_component(&evidence.material_fingerprint)
                )
            })
            .collect();
        evidence.sort_unstable();
        let material = format!(
            "recommendation-material/v1|{}|{}|{}",
            self.semantic_identity()?,
            claim_basis_label(self.claim_basis),
            evidence.join("|")
        );
        Ok(format!(
            "rec-material-v1-{}",
            stable_fingerprint(material.as_bytes())
        ))
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RecommendationLifecycleEvent {
    pub status: RecommendationStatus,
    pub actor: String,
    pub reason: String,
    pub recorded_at_unix_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub execution_goal_id: Option<String>,
}

impl RecommendationLifecycleEvent {
    pub fn validate(&self) -> Result<(), String> {
        validate_identifier("Recommendation lifecycle actor", &self.actor)?;
        validate_text(
            "Recommendation lifecycle reason",
            &self.reason,
            MAX_EVIDENCE_SUMMARY_CHARS,
        )?;
        if self.recorded_at_unix_ms == 0 {
            return Err("Recommendation lifecycle event requires a timestamp".into());
        }
        if let Some(goal_id) = self.execution_goal_id.as_deref() {
            validate_identifier("Recommendation execution goal id", goal_id)?;
        }
        if matches!(
            self.status,
            RecommendationStatus::Executing
                | RecommendationStatus::ActionBlocked
                | RecommendationStatus::Completed
        ) && self.execution_goal_id.is_none()
        {
            return Err(
                "Recommendation execution lifecycle events require a goal identifier".into(),
            );
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Recommendation {
    pub id: RecommendationId,
    pub subject_key: String,
    pub title: String,
    pub summary: String,
    pub rationale: String,
    pub evidence: Vec<RecommendationEvidence>,
    pub confidence: RecommendationConfidence,
    pub urgency: RecommendationUrgency,
    pub category: RecommendationCategory,
    pub domain: RecommendationDomain,
    pub claim_basis: RecommendationClaimBasis,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_benefit: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub risk: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proposed_action: Option<RecommendationActionIntent>,
    pub requires_approval: bool,
    pub ranking: RecommendationRankingSignals,
    pub rank_basis_points: u16,
    pub semantic_identity: String,
    pub material_identity: String,
    pub status: RecommendationStatus,
    pub created_at_unix_ms: u64,
    pub updated_at_unix_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at_unix_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub completed_at_unix_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub execution_goal_id: Option<String>,
    #[serde(default)]
    pub lifecycle: Vec<RecommendationLifecycleEvent>,
}

impl Recommendation {
    pub fn activate(
        candidate: RecommendationCandidate,
        requires_approval: bool,
        activated_at_unix_ms: u64,
    ) -> Result<Self, String> {
        candidate.validate()?;
        if activated_at_unix_ms < candidate.created_at_unix_ms {
            return Err("Recommendation cannot activate before it was created".into());
        }
        if requires_approval && candidate.proposed_action.is_none() {
            return Err("A recommendation without an action cannot require approval".into());
        }
        let rank_basis_points = candidate.rank_basis_points()?;
        let semantic_identity = candidate.semantic_identity()?;
        let material_identity = candidate.material_identity()?;
        let recommendation = Self {
            id: candidate.id,
            subject_key: candidate.subject_key,
            title: candidate.title,
            summary: candidate.summary,
            rationale: candidate.rationale,
            evidence: candidate.evidence,
            confidence: candidate.confidence,
            urgency: candidate.urgency,
            category: candidate.category,
            domain: candidate.domain,
            claim_basis: candidate.claim_basis,
            expected_benefit: candidate.expected_benefit,
            risk: candidate.risk,
            proposed_action: candidate.proposed_action,
            requires_approval,
            ranking: candidate.ranking,
            rank_basis_points,
            semantic_identity,
            material_identity,
            status: RecommendationStatus::Active,
            created_at_unix_ms: candidate.created_at_unix_ms,
            updated_at_unix_ms: activated_at_unix_ms,
            expires_at_unix_ms: candidate.expires_at_unix_ms,
            completed_at_unix_ms: None,
            execution_goal_id: None,
            lifecycle: vec![RecommendationLifecycleEvent {
                status: RecommendationStatus::Active,
                actor: "eevee-runtime".into(),
                reason: "Evidence-backed recommendation activated".into(),
                recorded_at_unix_ms: activated_at_unix_ms,
                execution_goal_id: None,
            }],
        };
        recommendation.validate()?;
        Ok(recommendation)
    }

    pub fn validate(&self) -> Result<(), String> {
        let candidate = RecommendationCandidate {
            id: self.id.clone(),
            subject_key: self.subject_key.clone(),
            title: self.title.clone(),
            summary: self.summary.clone(),
            rationale: self.rationale.clone(),
            evidence: self.evidence.clone(),
            confidence: self.confidence,
            urgency: self.urgency,
            category: self.category,
            domain: self.domain,
            claim_basis: self.claim_basis,
            expected_benefit: self.expected_benefit.clone(),
            risk: self.risk.clone(),
            proposed_action: self.proposed_action.clone(),
            ranking: self.ranking.clone(),
            created_at_unix_ms: self.created_at_unix_ms,
            expires_at_unix_ms: self.expires_at_unix_ms,
        };
        candidate.validate()?;
        if self.updated_at_unix_ms < self.created_at_unix_ms {
            return Err("Recommendation update cannot precede creation".into());
        }
        if self.rank_basis_points > 10_000 {
            return Err("Recommendation rank cannot exceed 10,000 basis points".into());
        }
        if self.rank_basis_points != candidate.rank_basis_points()? {
            return Err(
                "Recommendation rank does not match its deterministic ranking signals".into(),
            );
        }
        if self.requires_approval && self.proposed_action.is_none() {
            return Err("A recommendation without an action cannot require approval".into());
        }
        if self.lifecycle.is_empty() {
            return Err("A persisted recommendation requires lifecycle history".into());
        }
        if self.lifecycle.len() > MAX_LIFECYCLE_EVENTS {
            return Err(format!(
                "A recommendation cannot contain more than {MAX_LIFECYCLE_EVENTS} lifecycle events"
            ));
        }
        let mut previous_time = 0;
        let mut previous_status = RecommendationStatus::Candidate;
        for event in &self.lifecycle {
            event.validate()?;
            if event.recorded_at_unix_ms < previous_time {
                return Err("Recommendation lifecycle timestamps must be monotonic".into());
            }
            if !previous_status.can_transition_to(event.status) {
                return Err(format!(
                    "Invalid recommendation lifecycle transition from {previous_status:?} to {:?}",
                    event.status
                ));
            }
            previous_time = event.recorded_at_unix_ms;
            previous_status = event.status;
        }
        if previous_status != self.status {
            return Err("Recommendation status must match its final lifecycle event".into());
        }
        if self.updated_at_unix_ms != previous_time {
            return Err("Recommendation update time must match its final lifecycle event".into());
        }
        if matches!(
            self.status,
            RecommendationStatus::Executing
                | RecommendationStatus::ActionBlocked
                | RecommendationStatus::Completed
        ) {
            if self.proposed_action.is_none() {
                return Err("Executable recommendation states require a proposed action".into());
            }
            if self.execution_goal_id.is_none() {
                return Err("Executing recommendations require a linked goal".into());
            }
        }
        if self.execution_goal_id.is_some() && self.proposed_action.is_none() {
            return Err("A recommendation without an action cannot link an execution goal".into());
        }
        if self.status == RecommendationStatus::Completed {
            let completed = self
                .completed_at_unix_ms
                .ok_or_else(|| "Completed recommendations require a completion time".to_string())?;
            if completed != self.updated_at_unix_ms {
                return Err(
                    "Recommendation completion time must match its final lifecycle event".into(),
                );
            }
        } else if self.completed_at_unix_ms.is_some() {
            return Err("Only completed recommendations may have a completion time".into());
        }
        if self.status == RecommendationStatus::Expired
            && self
                .expires_at_unix_ms
                .is_none_or(|expires| expires > self.updated_at_unix_ms)
        {
            return Err(
                "An expired recommendation requires an expiry at or before its update time".into(),
            );
        }
        if self.semantic_identity != candidate.semantic_identity()? {
            return Err("Recommendation semantic identity does not match its content".into());
        }
        if self.material_identity != candidate.material_identity()? {
            return Err("Recommendation material identity does not match its evidence".into());
        }
        Ok(())
    }

    pub fn transition(
        &mut self,
        status: RecommendationStatus,
        actor: impl Into<String>,
        reason: impl Into<String>,
        recorded_at_unix_ms: u64,
        execution_goal_id: Option<String>,
    ) -> Result<(), String> {
        self.validate()?;
        if !self.status.can_transition_to(status) {
            return Err(format!(
                "Invalid recommendation lifecycle transition from {:?} to {status:?}",
                self.status
            ));
        }
        if recorded_at_unix_ms < self.updated_at_unix_ms {
            return Err("Recommendation lifecycle timestamps must be monotonic".into());
        }
        let mut next = self.clone();
        if let Some(goal_id) = execution_goal_id {
            validate_identifier("Recommendation execution goal id", &goal_id)?;
            if next
                .execution_goal_id
                .as_deref()
                .is_some_and(|existing| existing != goal_id)
            {
                return Err(
                    "A recommendation cannot be rebound to a different execution goal".into(),
                );
            }
            next.execution_goal_id = Some(goal_id);
        }
        if matches!(
            status,
            RecommendationStatus::Executing
                | RecommendationStatus::ActionBlocked
                | RecommendationStatus::Completed
        ) && next.execution_goal_id.is_none()
        {
            return Err("Executable recommendation states require a goal identifier".into());
        }
        if status == RecommendationStatus::Expired
            && next
                .expires_at_unix_ms
                .is_none_or(|expires| expires > recorded_at_unix_ms)
        {
            return Err("Recommendation cannot expire before its configured expiry".into());
        }
        let event = RecommendationLifecycleEvent {
            status,
            actor: actor.into(),
            reason: reason.into(),
            recorded_at_unix_ms,
            execution_goal_id: next.execution_goal_id.clone(),
        };
        event.validate()?;
        next.status = status;
        next.updated_at_unix_ms = recorded_at_unix_ms;
        next.completed_at_unix_ms =
            (status == RecommendationStatus::Completed).then_some(recorded_at_unix_ms);
        next.lifecycle.push(event);
        next.validate()?;
        *self = next;
        Ok(())
    }

    pub fn is_expired_at(&self, now_unix_ms: u64) -> bool {
        self.expires_at_unix_ms
            .is_some_and(|expires| now_unix_ms >= expires)
    }
}

fn validate_identifier(label: &str, value: &str) -> Result<(), String> {
    if value.is_empty()
        || value.len() > MAX_IDENTIFIER_BYTES
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b':'))
    {
        return Err(format!(
            "{label} must be 1-{MAX_IDENTIFIER_BYTES} ASCII identifier characters"
        ));
    }
    Ok(())
}

fn validate_text(label: &str, value: &str, max_chars: usize) -> Result<(), String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err(format!("{label} cannot be empty"));
    }
    if value.chars().count() > max_chars {
        return Err(format!("{label} cannot exceed {max_chars} characters"));
    }
    if value.chars().any(char::is_control) {
        return Err(format!("{label} cannot contain control characters"));
    }
    Ok(())
}

fn validate_optional_text(
    label: &str,
    value: Option<&str>,
    max_chars: usize,
) -> Result<(), String> {
    if let Some(value) = value {
        validate_text(label, value, max_chars)?;
    }
    Ok(())
}

fn validate_evidence_source(source: &EvidenceSource) -> Result<(), String> {
    let values: Vec<(&str, &str)> = match source {
        EvidenceSource::Tool {
            tool_id,
            tool_version,
            invocation_id,
        } => vec![
            ("Recommendation evidence tool id", tool_id),
            ("Recommendation evidence tool version", tool_version),
            (
                "Recommendation evidence invocation id",
                invocation_id.as_str(),
            ),
        ],
        EvidenceSource::Runtime {
            component,
            snapshot_id,
        } => vec![
            ("Recommendation evidence runtime component", component),
            ("Recommendation evidence snapshot id", snapshot_id),
        ],
        EvidenceSource::Test { suite, run_id } => vec![
            ("Recommendation evidence test suite", suite),
            ("Recommendation evidence test run id", run_id),
        ],
        EvidenceSource::Agent { agent_id, run_id } => vec![
            ("Recommendation evidence agent id", agent_id),
            ("Recommendation evidence agent run id", run_id),
        ],
        EvidenceSource::OwnerApproval { approval_id } => {
            vec![("Recommendation evidence approval id", approval_id)]
        }
    };
    for (label, value) in values {
        validate_identifier(label, value)?;
    }
    Ok(())
}

fn validate_evidence_reference_bounds(reference: &EvidenceReference) -> Result<(), String> {
    match reference {
        EvidenceReference::Artifact { locator, digest } => {
            validate_text("Evidence artifact locator", locator, MAX_SCOPE_CHARS)?;
            validate_optional_text(
                "Evidence artifact digest",
                digest.as_deref(),
                MAX_METRIC_TEXT_CHARS,
            )?;
        }
        EvidenceReference::Process { executable, .. } => {
            validate_text("Evidence process executable", executable, MAX_SCOPE_CHARS)?;
        }
        EvidenceReference::Log { source, locator } => {
            validate_text("Evidence log source", source, MAX_METRIC_TEXT_CHARS)?;
            validate_text("Evidence log locator", locator, MAX_SCOPE_CHARS)?;
        }
        EvidenceReference::Api {
            provider,
            reference_id,
        } => {
            validate_text("Evidence API provider", provider, MAX_METRIC_TEXT_CHARS)?;
            validate_text("Evidence API reference id", reference_id, MAX_SCOPE_CHARS)?;
        }
        EvidenceReference::Application {
            application_id,
            state_reference,
        } => {
            validate_identifier("Evidence application id", application_id)?;
            validate_text(
                "Evidence application state reference",
                state_reference,
                MAX_SCOPE_CHARS,
            )?;
        }
    }
    Ok(())
}

fn normalize_identity_component(value: &str) -> String {
    value
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

fn claim_basis_label(value: RecommendationClaimBasis) -> &'static str {
    match value {
        RecommendationClaimBasis::Observation => "observation",
        RecommendationClaimBasis::Inference => "inference",
        RecommendationClaimBasis::Correlation => "correlation",
        RecommendationClaimBasis::Causal => "causal",
    }
}

fn contains_unqualified_causal_language(value: &str) -> bool {
    let normalized = value
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    [
        " caused ",
        " causes ",
        " causing ",
        " because of ",
        " led to ",
        " leads to ",
        " resulted in ",
        " results in ",
        " responsible for ",
        " drives ",
        " drove ",
    ]
    .iter()
    .any(|phrase| {
        let padded = format!(" {normalized} ");
        padded.contains(phrase)
    })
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

fn canonical_json(value: &Value) -> Result<String, String> {
    fn write(value: &Value, output: &mut String) -> Result<(), String> {
        match value {
            Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {
                output.push_str(&serde_json::to_string(value).map_err(|error| error.to_string())?);
            }
            Value::Array(values) => {
                output.push('[');
                for (index, value) in values.iter().enumerate() {
                    if index > 0 {
                        output.push(',');
                    }
                    write(value, output)?;
                }
                output.push(']');
            }
            Value::Object(values) => {
                output.push('{');
                let mut entries: Vec<_> = values.iter().collect();
                entries.sort_unstable_by_key(|(key, _)| *key);
                for (index, (key, value)) in entries.into_iter().enumerate() {
                    if index > 0 {
                        output.push(',');
                    }
                    output
                        .push_str(&serde_json::to_string(key).map_err(|error| error.to_string())?);
                    output.push(':');
                    write(value, output)?;
                }
                output.push('}');
            }
        }
        Ok(())
    }

    let mut output = String::new();
    write(value, &mut output)?;
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::InvocationId;
    use serde_json::json;

    fn evidence(id: &str, fingerprint: &str) -> RecommendationEvidence {
        RecommendationEvidence {
            id: EvidenceId::new(id).unwrap(),
            source: EvidenceSource::Runtime {
                component: "goal-execution".into(),
                snapshot_id: "snapshot-42".into(),
            },
            summary: "The verified test suite exited successfully.".into(),
            observed_at_unix_ms: 1_000,
            verdict: EvidenceVerdict::Verified,
            basis: EvidenceBasis::Direct,
            confidence: EvidenceConfidence {
                basis_points: 9_500,
                rationale: "Direct process receipt".into(),
            },
            claim_basis: RecommendationClaimBasis::Observation,
            causal_method: None,
            metric_comparison: None,
            material_fingerprint: fingerprint.into(),
            references: vec![EvidenceReference::Log {
                source: "cargo-test".into(),
                locator: "run-42".into(),
            }],
        }
    }

    fn action(arguments: Value) -> RecommendationActionIntent {
        RecommendationActionIntent {
            tool_id: "eevee.runtime.inspect".into(),
            arguments,
            exact_scope: "Eevee runtime health".into(),
            consequence: "Reads current runtime state without changing it.".into(),
        }
    }

    fn sample_candidate() -> RecommendationCandidate {
        RecommendationCandidate {
            id: RecommendationId::new("recommendation-1").unwrap(),
            subject_key: "runtime.health".into(),
            title: "Verify runtime health".into(),
            summary: "Run the registered runtime inspection.".into(),
            rationale: "The last verified snapshot should be refreshed before further work.".into(),
            evidence: vec![evidence("evidence-1", "sha256:abc123")],
            confidence: RecommendationConfidence::High,
            urgency: RecommendationUrgency::Medium,
            category: RecommendationCategory::NextAction,
            domain: RecommendationDomain::General,
            claim_basis: RecommendationClaimBasis::Observation,
            expected_benefit: Some("Confirms that the execution substrate is ready.".into()),
            risk: Some("Read-only inspection may reveal a runtime blocker.".into()),
            proposed_action: Some(action(json!({}))),
            ranking: RecommendationRankingSignals {
                relevance_basis_points: 9_000,
                expected_benefit_basis_points: 7_500,
                estimated_cost_basis_points: 500,
            },
            created_at_unix_ms: 1_000,
            expires_at_unix_ms: Some(10_000),
        }
    }

    #[test]
    fn proactivity_defaults_to_chief_of_staff() {
        assert_eq!(ProactivityLevel::default(), ProactivityLevel::ChiefOfStaff);
        let policy = ProactivityLevel::default().policy();
        assert!(policy.automatically_evaluate_material_changes);
        assert!(policy.automatically_surface);
        assert_eq!(policy.maximum_surface_count, 5);
    }

    #[test]
    fn proactivity_levels_change_thresholds_monitoring_limits_and_cooldowns() {
        let reactive = ProactivityLevel::Reactive.policy();
        let balanced = ProactivityLevel::Balanced.policy();
        let proactive = ProactivityLevel::Proactive.policy();
        let chief = ProactivityLevel::ChiefOfStaff.policy();

        assert!(!reactive.automatically_evaluate_material_changes);
        assert!(!reactive.automatically_surface);
        assert!(balanced.minimum_rank_basis_points > proactive.minimum_rank_basis_points);
        assert!(proactive.minimum_rank_basis_points > chief.minimum_rank_basis_points);
        assert!(balanced.maximum_surface_count < proactive.maximum_surface_count);
        assert!(proactive.maximum_surface_count < chief.maximum_surface_count);
        assert!(balanced.cooldown_ms > proactive.cooldown_ms);
        assert!(proactive.cooldown_ms > chief.cooldown_ms);
    }

    #[test]
    fn statuses_expose_terminal_state_and_only_valid_transitions() {
        assert!(RecommendationStatus::Completed.is_terminal());
        assert!(RecommendationStatus::Rejected.is_terminal());
        assert!(!RecommendationStatus::ActionBlocked.is_terminal());
        assert!(RecommendationStatus::Candidate.can_transition_to(RecommendationStatus::Active));
        assert!(RecommendationStatus::Active.can_transition_to(RecommendationStatus::Accepted));
        assert!(RecommendationStatus::Accepted.can_transition_to(RecommendationStatus::Executing));
        assert!(RecommendationStatus::Executing.can_transition_to(RecommendationStatus::Completed));
        assert!(!RecommendationStatus::Active.can_transition_to(RecommendationStatus::Completed));
        assert!(!RecommendationStatus::Completed.can_transition_to(RecommendationStatus::Active));
    }

    #[test]
    fn valid_evidence_backed_candidate_round_trips() {
        let candidate = sample_candidate();
        candidate.validate().unwrap();
        let encoded = serde_json::to_string(&candidate).unwrap();
        let restored: RecommendationCandidate = serde_json::from_str(&encoded).unwrap();
        assert_eq!(restored, candidate);
    }

    #[test]
    fn every_candidate_requires_evidence() {
        let mut candidate = sample_candidate();
        candidate.evidence.clear();
        assert_eq!(
            candidate.validate().unwrap_err(),
            "Every recommendation candidate requires supporting evidence"
        );
    }

    #[test]
    fn evidence_must_be_verified_referenced_and_confident() {
        let mut candidate = sample_candidate();
        candidate.evidence[0].verdict = EvidenceVerdict::Unverified;
        assert!(
            candidate
                .validate()
                .unwrap_err()
                .contains("verified verdict")
        );

        let mut candidate = sample_candidate();
        candidate.evidence[0].basis = EvidenceBasis::Unverified;
        assert!(candidate.validate().unwrap_err().contains("Unverified"));

        let mut candidate = sample_candidate();
        candidate.evidence[0].references.clear();
        assert!(
            candidate
                .validate()
                .unwrap_err()
                .contains("concrete reference")
        );

        let mut candidate = sample_candidate();
        candidate.evidence[0].confidence.basis_points = 0;
        assert!(
            candidate
                .validate()
                .unwrap_err()
                .contains("greater than zero")
        );
    }

    #[test]
    fn evidence_identifiers_must_be_unique() {
        let mut candidate = sample_candidate();
        candidate.evidence.push(candidate.evidence[0].clone());
        assert!(candidate.validate().unwrap_err().contains("must be unique"));
    }

    #[test]
    fn correlation_cannot_be_promoted_to_causation() {
        let mut candidate = sample_candidate();
        candidate.claim_basis = RecommendationClaimBasis::Causal;
        candidate.evidence[0].claim_basis = RecommendationClaimBasis::Correlation;
        assert!(
            candidate
                .validate()
                .unwrap_err()
                .contains("documented causal method")
        );
    }

    #[test]
    fn correlation_cannot_hide_causal_certainty_in_generated_copy() {
        for causal_copy in [
            "The upload schedule caused the improvement.",
            "Retention increased because of the new opening.",
            "The thumbnail change led to more subscribers.",
            "The format drives conversion.",
        ] {
            let mut candidate = sample_candidate();
            candidate.claim_basis = RecommendationClaimBasis::Correlation;
            candidate.evidence[0].claim_basis = RecommendationClaimBasis::Correlation;
            candidate.rationale = causal_copy.into();
            assert!(
                candidate
                    .validate()
                    .unwrap_err()
                    .contains("cannot claim causation"),
                "{causal_copy:?} unexpectedly passed"
            );
        }

        let mut candidate = sample_candidate();
        candidate.claim_basis = RecommendationClaimBasis::Correlation;
        candidate.evidence[0].claim_basis = RecommendationClaimBasis::Correlation;
        candidate.rationale =
            "The timing change is associated with higher retention; causation is unproven.".into();
        candidate.validate().unwrap();
    }

    #[test]
    fn causal_evidence_requires_direct_basis_and_a_method() {
        let mut candidate = sample_candidate();
        candidate.claim_basis = RecommendationClaimBasis::Causal;
        candidate.evidence[0].claim_basis = RecommendationClaimBasis::Causal;
        assert!(
            candidate
                .validate()
                .unwrap_err()
                .contains("documented causal method")
        );

        candidate.evidence[0].causal_method =
            Some("Randomized controlled experiment with a pre-registered analysis.".into());
        candidate.evidence[0].basis = EvidenceBasis::Inferred;
        assert!(candidate.validate().unwrap_err().contains("must be direct"));

        candidate.evidence[0].basis = EvidenceBasis::Direct;
        candidate.validate().unwrap();
    }

    #[test]
    fn noncausal_evidence_cannot_carry_a_causal_method() {
        let mut candidate = sample_candidate();
        candidate.evidence[0].causal_method = Some("Unsupported method".into());
        assert!(
            candidate
                .validate()
                .unwrap_err()
                .contains("Only causal evidence")
        );
    }

    #[test]
    fn analytics_recommendations_require_metric_values_and_comparison_periods() {
        let mut candidate = sample_candidate();
        candidate.domain = RecommendationDomain::YoutubeAnalytics;
        candidate.claim_basis = RecommendationClaimBasis::Correlation;
        candidate.evidence[0].claim_basis = RecommendationClaimBasis::Correlation;
        assert!(
            candidate
                .validate()
                .unwrap_err()
                .contains("underlying metric")
        );

        candidate.evidence[0].metric_comparison = Some(MetricComparison {
            metric: "audience_retention".into(),
            current_value: "41.2".into(),
            baseline_value: "48.8".into(),
            unit: "percent".into(),
            current_period_start_unix_ms: 2_000,
            current_period_end_unix_ms: 3_000,
            baseline_period_start_unix_ms: 1_000,
            baseline_period_end_unix_ms: 2_000,
            sample_size: Some(120),
        });
        candidate.validate().unwrap();
    }

    #[test]
    fn invalid_metric_periods_and_samples_fail() {
        let comparison = MetricComparison {
            metric: "retention".into(),
            current_value: "40".into(),
            baseline_value: "50".into(),
            unit: "percent".into(),
            current_period_start_unix_ms: 3,
            current_period_end_unix_ms: 3,
            baseline_period_start_unix_ms: 1,
            baseline_period_end_unix_ms: 2,
            sample_size: Some(1),
        };
        assert!(
            comparison
                .validate()
                .unwrap_err()
                .contains("positive duration")
        );

        let mut comparison = comparison;
        comparison.current_period_end_unix_ms = 4;
        comparison.sample_size = Some(0);
        assert!(
            comparison
                .validate()
                .unwrap_err()
                .contains("greater than zero")
        );
    }

    #[test]
    fn semantic_identity_ignores_generated_copy_and_evidence_order() {
        let first = sample_candidate();
        let mut second = sample_candidate();
        second.title = "A completely different model-generated title".into();
        second.summary = "Different prose does not evade semantic deduplication.".into();
        second.rationale = "Identity rests on subject, category, and typed action.".into();
        second.evidence = vec![
            evidence("evidence-2", "sha256:def456"),
            evidence("evidence-1", "sha256:abc123"),
        ];

        assert_eq!(
            first.semantic_identity().unwrap(),
            second.semantic_identity().unwrap()
        );
    }

    #[test]
    fn semantic_identity_canonicalizes_json_object_key_order() {
        let mut first = sample_candidate();
        first.proposed_action = Some(action(json!({"a": 1, "b": {"c": 2, "d": 3}})));
        let mut second = sample_candidate();
        second.proposed_action = Some(action(
            serde_json::from_str(r#"{"b":{"d":3,"c":2},"a":1}"#).unwrap(),
        ));
        assert_eq!(
            first.semantic_identity().unwrap(),
            second.semantic_identity().unwrap()
        );
    }

    #[test]
    fn semantic_identity_changes_with_typed_action_parameters() {
        let mut first = sample_candidate();
        first.proposed_action = Some(action(json!({"application": "Xcode"})));
        let mut second = first.clone();
        second.proposed_action = Some(action(json!({"application": "Finder"})));
        assert_ne!(
            first.semantic_identity().unwrap(),
            second.semantic_identity().unwrap()
        );
    }

    #[test]
    fn material_identity_is_order_independent_and_ignores_timestamps() {
        let mut first = sample_candidate();
        first.evidence = vec![
            evidence("evidence-1", "sha256:abc123"),
            evidence("evidence-2", "sha256:def456"),
        ];
        let mut second = first.clone();
        second.evidence.reverse();
        second.evidence[0].observed_at_unix_ms = 9_999;
        second.created_at_unix_ms = 5_000;
        second.expires_at_unix_ms = Some(20_000);
        assert_eq!(
            first.material_identity().unwrap(),
            second.material_identity().unwrap()
        );
    }

    #[test]
    fn material_identity_changes_only_when_material_fingerprint_changes() {
        let first = sample_candidate();
        let mut second = first.clone();
        second.evidence[0].material_fingerprint = "sha256:changed".into();
        assert_ne!(
            first.material_identity().unwrap(),
            second.material_identity().unwrap()
        );
    }

    #[test]
    fn action_intent_cannot_deserialize_model_supplied_security_metadata() {
        for forbidden in [
            ("risk", json!("critical")),
            ("approval_requirement", json!("never")),
            ("timeout_ms", json!(999_999)),
            ("tool_version", json!("attacker-controlled")),
            ("permission_scope", json!("everything")),
            ("audit_behavior", json!("none")),
        ] {
            let mut value = json!({
                "tool_id": "eevee.runtime.inspect",
                "arguments": {},
                "exact_scope": "runtime",
                "consequence": "read only"
            });
            value[forbidden.0] = forbidden.1;
            assert!(
                serde_json::from_value::<RecommendationActionIntent>(value).is_err(),
                "{} unexpectedly deserialized",
                forbidden.0
            );
        }
    }

    #[test]
    fn action_intent_requires_typed_bounded_arguments() {
        let mut intent = action(json!("not-an-object"));
        assert!(intent.validate().unwrap_err().contains("typed JSON object"));

        intent.arguments = json!({"payload": "x".repeat(MAX_ACTION_ARGUMENT_BYTES)});
        assert!(intent.validate().unwrap_err().contains("cannot exceed"));
    }

    #[test]
    fn schemas_bound_text_evidence_references_and_lifecycle() {
        let mut candidate = sample_candidate();
        candidate.title = "x".repeat(MAX_TITLE_CHARS + 1);
        assert!(candidate.validate().unwrap_err().contains("title"));

        let mut candidate = sample_candidate();
        candidate.evidence = (0..=MAX_EVIDENCE_PER_RECOMMENDATION)
            .map(|index| evidence(&format!("evidence-{index}"), &format!("digest:{index}")))
            .collect();
        assert!(
            candidate
                .validate()
                .unwrap_err()
                .contains("cannot cite more")
        );

        let mut candidate = sample_candidate();
        candidate.evidence[0].references = (0..=MAX_REFERENCES_PER_EVIDENCE)
            .map(|index| EvidenceReference::Log {
                source: "suite".into(),
                locator: format!("run-{index}"),
            })
            .collect();
        assert!(
            candidate
                .validate()
                .unwrap_err()
                .contains("cannot contain more")
        );

        let mut recommendation =
            Recommendation::activate(sample_candidate(), false, 1_001).unwrap();
        recommendation.lifecycle = (0..=MAX_LIFECYCLE_EVENTS)
            .map(|index| RecommendationLifecycleEvent {
                status: RecommendationStatus::Active,
                actor: "owner".into(),
                reason: "bounded".into(),
                recorded_at_unix_ms: 1_001 + index as u64,
                execution_goal_id: None,
            })
            .collect();
        assert!(
            recommendation
                .validate()
                .unwrap_err()
                .contains("cannot contain more")
        );
    }

    #[test]
    fn expiry_is_strict_and_boundary_is_expired() {
        let mut candidate = sample_candidate();
        candidate.expires_at_unix_ms = Some(candidate.created_at_unix_ms);
        assert!(
            candidate
                .validate()
                .unwrap_err()
                .contains("later than creation")
        );

        let candidate = sample_candidate();
        assert!(!candidate.is_expired_at(9_999));
        assert!(candidate.is_expired_at(10_000));
    }

    #[test]
    fn expired_state_requires_a_reached_expiry() {
        let mut recommendation =
            Recommendation::activate(sample_candidate(), false, 1_100).unwrap();
        recommendation.status = RecommendationStatus::Expired;
        recommendation.updated_at_unix_ms = 9_999;
        recommendation.lifecycle.push(RecommendationLifecycleEvent {
            status: RecommendationStatus::Expired,
            actor: "eevee-runtime".into(),
            reason: "Recommendation lifetime elapsed".into(),
            recorded_at_unix_ms: 9_999,
            execution_goal_id: None,
        });
        assert!(
            recommendation
                .validate()
                .unwrap_err()
                .contains("expiry at or before")
        );

        recommendation.updated_at_unix_ms = 10_000;
        recommendation
            .lifecycle
            .last_mut()
            .unwrap()
            .recorded_at_unix_ms = 10_000;
        recommendation.validate().unwrap();
    }

    #[test]
    fn ranking_is_deterministic_bounded_and_rewards_value_over_cost() {
        let strong = RecommendationRankingSignals {
            relevance_basis_points: 10_000,
            expected_benefit_basis_points: 10_000,
            estimated_cost_basis_points: 0,
        };
        let weak = RecommendationRankingSignals {
            relevance_basis_points: 2_000,
            expected_benefit_basis_points: 1_000,
            estimated_cost_basis_points: 10_000,
        };
        let first = strong
            .rank_basis_points(RecommendationConfidence::High, RecommendationUrgency::High)
            .unwrap();
        let second = strong
            .rank_basis_points(RecommendationConfidence::High, RecommendationUrgency::High)
            .unwrap();
        assert_eq!(first, 10_000);
        assert_eq!(first, second);
        assert!(
            first
                > weak
                    .rank_basis_points(RecommendationConfidence::Low, RecommendationUrgency::None)
                    .unwrap()
        );
    }

    #[test]
    fn ranking_rejects_out_of_range_signals() {
        let invalid = RecommendationRankingSignals {
            relevance_basis_points: 10_001,
            expected_benefit_basis_points: 0,
            estimated_cost_basis_points: 0,
        };
        assert!(invalid.validate().unwrap_err().contains("cannot exceed"));
    }

    #[test]
    fn activation_computes_identities_rank_and_lifecycle() {
        let candidate = sample_candidate();
        let expected_semantic = candidate.semantic_identity().unwrap();
        let expected_material = candidate.material_identity().unwrap();
        let expected_rank = candidate.rank_basis_points().unwrap();
        let recommendation = Recommendation::activate(candidate, false, 1_100).unwrap();
        assert_eq!(recommendation.status, RecommendationStatus::Active);
        assert_eq!(recommendation.semantic_identity, expected_semantic);
        assert_eq!(recommendation.material_identity, expected_material);
        assert_eq!(recommendation.rank_basis_points, expected_rank);
        assert_eq!(recommendation.lifecycle.len(), 1);
        recommendation.validate().unwrap();
    }

    #[test]
    fn persisted_rank_must_match_its_inputs() {
        let mut recommendation =
            Recommendation::activate(sample_candidate(), false, 1_100).unwrap();
        recommendation.rank_basis_points = recommendation.rank_basis_points.saturating_sub(1);
        assert!(
            recommendation
                .validate()
                .unwrap_err()
                .contains("deterministic ranking signals")
        );
    }

    #[test]
    fn transition_api_preserves_a_valid_lifecycle_and_goal_binding() {
        let mut recommendation = Recommendation::activate(sample_candidate(), true, 1_100).unwrap();
        recommendation
            .transition(
                RecommendationStatus::Accepted,
                "owner",
                "Owner accepted the recommendation",
                1_200,
                None,
            )
            .unwrap();
        recommendation
            .transition(
                RecommendationStatus::Executing,
                "eevee-runtime",
                "Registered goal created",
                1_300,
                Some("goal-1".into()),
            )
            .unwrap();
        recommendation
            .transition(
                RecommendationStatus::Completed,
                "eevee-runtime",
                "Linked goal completed with verified evidence",
                1_400,
                Some("goal-1".into()),
            )
            .unwrap();

        assert_eq!(recommendation.status, RecommendationStatus::Completed);
        assert_eq!(recommendation.execution_goal_id.as_deref(), Some("goal-1"));
        assert_eq!(recommendation.completed_at_unix_ms, Some(1_400));
        recommendation.validate().unwrap();
    }

    #[test]
    fn transition_api_rejects_rebinding_and_does_not_mutate_on_failure() {
        let mut recommendation =
            Recommendation::activate(sample_candidate(), false, 1_100).unwrap();
        recommendation
            .transition(
                RecommendationStatus::Accepted,
                "owner",
                "Accepted",
                1_200,
                Some("goal-1".into()),
            )
            .unwrap();
        let before = recommendation.clone();
        assert!(
            recommendation
                .transition(
                    RecommendationStatus::Executing,
                    "eevee-runtime",
                    "Attempted rebind",
                    1_300,
                    Some("goal-2".into()),
                )
                .unwrap_err()
                .contains("different execution goal")
        );
        assert_eq!(recommendation, before);
    }

    #[test]
    fn recommendation_without_an_action_cannot_require_approval() {
        let mut candidate = sample_candidate();
        candidate.proposed_action = None;
        assert!(
            Recommendation::activate(candidate, true, 1_100)
                .unwrap_err()
                .contains("without an action")
        );
    }

    #[test]
    fn activation_cannot_precede_creation() {
        assert!(
            Recommendation::activate(sample_candidate(), false, 999)
                .unwrap_err()
                .contains("before it was created")
        );
    }

    #[test]
    fn persisted_identity_tampering_is_detected() {
        let mut recommendation =
            Recommendation::activate(sample_candidate(), false, 1_100).unwrap();
        recommendation.semantic_identity = "rec-semantic-v1-forged".into();
        assert!(
            recommendation
                .validate()
                .unwrap_err()
                .contains("semantic identity")
        );

        let mut recommendation =
            Recommendation::activate(sample_candidate(), false, 1_100).unwrap();
        recommendation.material_identity = "rec-material-v1-forged".into();
        assert!(
            recommendation
                .validate()
                .unwrap_err()
                .contains("material identity")
        );
    }

    #[test]
    fn completed_lifecycle_requires_a_goal_and_exact_completion_time() {
        let mut recommendation =
            Recommendation::activate(sample_candidate(), false, 1_100).unwrap();
        recommendation.status = RecommendationStatus::Completed;
        recommendation.updated_at_unix_ms = 1_200;
        recommendation.completed_at_unix_ms = Some(1_200);
        recommendation.lifecycle.push(RecommendationLifecycleEvent {
            status: RecommendationStatus::Completed,
            actor: "eevee-runtime".into(),
            reason: "Linked goal verified".into(),
            recorded_at_unix_ms: 1_200,
            execution_goal_id: None,
        });
        assert!(
            recommendation
                .validate()
                .unwrap_err()
                .contains("goal identifier")
        );

        recommendation.execution_goal_id = Some("goal-1".into());
        recommendation
            .lifecycle
            .last_mut()
            .unwrap()
            .execution_goal_id = Some("goal-1".into());
        assert!(
            recommendation
                .validate()
                .unwrap_err()
                .contains("Invalid recommendation lifecycle transition")
        );
    }

    #[test]
    fn lifecycle_rejects_nonmonotonic_and_mismatched_status() {
        let mut recommendation =
            Recommendation::activate(sample_candidate(), false, 1_100).unwrap();
        recommendation.status = RecommendationStatus::Accepted;
        recommendation.updated_at_unix_ms = 1_050;
        recommendation.lifecycle.push(RecommendationLifecycleEvent {
            status: RecommendationStatus::Accepted,
            actor: "owner".into(),
            reason: "Accepted".into(),
            recorded_at_unix_ms: 1_050,
            execution_goal_id: None,
        });
        assert!(recommendation.validate().unwrap_err().contains("monotonic"));

        let mut recommendation =
            Recommendation::activate(sample_candidate(), false, 1_100).unwrap();
        recommendation.status = RecommendationStatus::Accepted;
        assert!(
            recommendation
                .validate()
                .unwrap_err()
                .contains("final lifecycle")
        );
    }

    #[test]
    fn evidence_sources_are_structured_and_bounded() {
        let mut item = evidence("evidence-1", "digest");
        item.source = EvidenceSource::Tool {
            tool_id: "eevee.runtime.inspect".into(),
            tool_version: "1.0.0".into(),
            invocation_id: InvocationId::new("invocation-1").unwrap(),
        };
        item.validate().unwrap();

        item.source = EvidenceSource::Runtime {
            component: "".into(),
            snapshot_id: "snapshot".into(),
        };
        assert!(
            item.validate()
                .unwrap_err()
                .contains("ASCII identifier characters")
        );
    }

    #[test]
    fn deserialized_recommendation_and_evidence_ids_are_revalidated() {
        let mut candidate_value = serde_json::to_value(sample_candidate()).unwrap();
        candidate_value["id"] = json!("invalid recommendation id");
        let candidate: RecommendationCandidate =
            serde_json::from_value(candidate_value).expect("serde shape remains valid");
        assert!(
            candidate
                .validate()
                .unwrap_err()
                .contains("RecommendationId")
        );

        let mut candidate = sample_candidate();
        candidate.evidence[0].id = EvidenceId("invalid evidence id".into());
        assert!(
            candidate
                .validate()
                .unwrap_err()
                .contains("Recommendation evidence id")
        );
    }

    #[test]
    fn recommendation_evidence_references_are_bounded() {
        let mut item = evidence("evidence-1", "digest");
        item.references = vec![EvidenceReference::Log {
            source: "suite".into(),
            locator: "x".repeat(MAX_SCOPE_CHARS + 1),
        }];
        assert!(
            item.validate()
                .unwrap_err()
                .contains("Evidence log locator")
        );
    }

    #[test]
    fn action_intent_contains_no_tool_security_fields() {
        let value = serde_json::to_value(action(json!({}))).unwrap();
        for forbidden in [
            "tool_version",
            "permission_scope",
            "risk",
            "approval_requirement",
            "timeout_ms",
            "retry_policy",
            "verification",
            "audit_behavior",
            "availability",
            "interruption_policy",
        ] {
            assert!(value.get(forbidden).is_none(), "{forbidden} leaked");
        }
    }

    #[test]
    fn enum_serialization_uses_stable_snake_case_contracts() {
        assert_eq!(
            serde_json::to_value(ProactivityLevel::ChiefOfStaff).unwrap(),
            json!("chief_of_staff")
        );
        assert_eq!(
            serde_json::to_value(RecommendationCategory::NextAction).unwrap(),
            json!("next_action")
        );
        assert_eq!(
            serde_json::to_value(RecommendationStatus::ActionBlocked).unwrap(),
            json!("action_blocked")
        );
        assert_eq!(
            serde_json::to_value(RecommendationDomain::YoutubeAnalytics).unwrap(),
            json!("youtube_analytics")
        );
    }

    #[test]
    fn identifiers_are_strictly_bounded() {
        assert!(RecommendationId::new("rec:one_2.3").is_ok());
        assert!(RecommendationId::new("").is_err());
        assert!(RecommendationId::new("contains spaces").is_err());
        assert!(RecommendationId::new("x".repeat(MAX_IDENTIFIER_BYTES + 1)).is_err());
    }
}
