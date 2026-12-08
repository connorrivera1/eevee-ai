use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ResearchMode {
    Quick,
    Deep,
    Detective,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ResearchStatus {
    Open,
    Collecting,
    TestingHypotheses,
    DiminishingReturns,
    Concluded,
    Blocked,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceAuthority {
    Primary,
    Official,
    IndependentExpert,
    ReputableSecondary,
    UnverifiedSecondary,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchSource {
    pub id: String,
    pub title: String,
    pub locator: String,
    pub publisher: String,
    pub authority: SourceAuthority,
    pub reliability_milli: u16,
    pub published_at_unix_ms: Option<u64>,
    pub retrieved_at_unix_ms: u64,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ClaimStrength {
    Observation,
    Inference,
    Established,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchClaim {
    pub id: String,
    pub text: String,
    pub strength: ClaimStrength,
    pub confidence_milli: u16,
    #[serde(default)]
    pub supporting_evidence_ids: BTreeSet<String>,
    #[serde(default)]
    pub refuting_evidence_ids: BTreeSet<String>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceRelation {
    Supports,
    Refutes,
    ContextOnly,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchEvidence {
    pub id: String,
    pub source_id: String,
    pub claim_id: String,
    pub relation: EvidenceRelation,
    pub summary: String,
    pub observed_at_unix_ms: Option<u64>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum HypothesisDisposition {
    Open,
    Leading,
    Weakened,
    RuledOut,
    Supported,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchHypothesis {
    pub id: String,
    pub statement: String,
    pub disposition: HypothesisDisposition,
    pub confidence_milli: u16,
    #[serde(default)]
    pub predicted_observations: Vec<String>,
    #[serde(default)]
    pub disconfirming_evidence_ids: BTreeSet<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchLead {
    pub id: String,
    pub question: String,
    pub priority: u8,
    pub followed: bool,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct TimelineEvent {
    pub id: String,
    pub occurred_at_unix_ms: u64,
    pub label: String,
    #[serde(default)]
    pub evidence_ids: BTreeSet<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchContradiction {
    pub id: String,
    pub claim_id: String,
    pub supporting_evidence_id: String,
    pub refuting_evidence_id: String,
    pub resolution: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchProgress {
    pub phase: String,
    pub summary: String,
    pub material: bool,
    pub recorded_at_unix_ms: u64,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchConclusion {
    pub summary: String,
    pub supported_claim_ids: BTreeSet<String>,
    pub remaining_uncertainty: Vec<String>,
    pub concluded_at_unix_ms: u64,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchCase {
    pub id: String,
    pub workspace_id: Option<String>,
    pub objective: String,
    pub mode: ResearchMode,
    pub status: ResearchStatus,
    #[serde(default)]
    pub sources: BTreeMap<String, ResearchSource>,
    #[serde(default)]
    pub claims: BTreeMap<String, ResearchClaim>,
    #[serde(default)]
    pub evidence: BTreeMap<String, ResearchEvidence>,
    #[serde(default)]
    pub hypotheses: BTreeMap<String, ResearchHypothesis>,
    #[serde(default)]
    pub leads: BTreeMap<String, ResearchLead>,
    #[serde(default)]
    pub timeline: BTreeMap<String, TimelineEvent>,
    #[serde(default)]
    pub contradictions: BTreeMap<String, ResearchContradiction>,
    #[serde(default)]
    pub open_questions: Vec<String>,
    #[serde(default)]
    pub worker_execution_ids: BTreeSet<String>,
    #[serde(default)]
    pub progress: Vec<ResearchProgress>,
    pub selected_object_id: Option<String>,
    pub conclusion: Option<ResearchConclusion>,
    pub no_material_finding_rounds: u8,
    pub created_at_unix_ms: u64,
    pub updated_at_unix_ms: u64,
}

impl ResearchCase {
    pub fn new(
        id: impl Into<String>,
        objective: impl Into<String>,
        mode: ResearchMode,
        workspace_id: Option<String>,
        now_unix_ms: u64,
    ) -> Result<Self, String> {
        let case = Self {
            id: id.into(),
            workspace_id,
            objective: objective.into(),
            mode,
            status: ResearchStatus::Open,
            sources: BTreeMap::new(),
            claims: BTreeMap::new(),
            evidence: BTreeMap::new(),
            hypotheses: BTreeMap::new(),
            leads: BTreeMap::new(),
            timeline: BTreeMap::new(),
            contradictions: BTreeMap::new(),
            open_questions: Vec::new(),
            worker_execution_ids: BTreeSet::new(),
            progress: Vec::new(),
            selected_object_id: None,
            conclusion: None,
            no_material_finding_rounds: 0,
            created_at_unix_ms: now_unix_ms,
            updated_at_unix_ms: now_unix_ms,
        };
        case.validate()?;
        Ok(case)
    }

    pub fn add_source(&mut self, source: ResearchSource) -> Result<(), String> {
        validate_id(&source.id)?;
        validate_text("Research source title", &source.title)?;
        validate_text("Research source locator", &source.locator)?;
        if source.reliability_milli > 1_000 {
            return Err("Source reliability must be 0-1000".into());
        }
        if self.sources.insert(source.id.clone(), source).is_some() {
            return Err("Research source already exists".into());
        }
        self.status = ResearchStatus::Collecting;
        Ok(())
    }

    pub fn add_claim(&mut self, claim: ResearchClaim) -> Result<(), String> {
        validate_id(&claim.id)?;
        validate_text("Research claim", &claim.text)?;
        if claim.confidence_milli > 1_000 {
            return Err("Claim confidence must be 0-1000".into());
        }
        if claim.strength == ClaimStrength::Established {
            return Err("A new claim cannot begin as established".into());
        }
        if self.claims.insert(claim.id.clone(), claim).is_some() {
            return Err("Research claim already exists".into());
        }
        Ok(())
    }

    pub fn add_evidence(&mut self, evidence: ResearchEvidence) -> Result<(), String> {
        validate_id(&evidence.id)?;
        validate_text("Research evidence summary", &evidence.summary)?;
        if !self.sources.contains_key(&evidence.source_id) {
            return Err("Research evidence names an unknown source".into());
        }
        let claim = self
            .claims
            .get_mut(&evidence.claim_id)
            .ok_or_else(|| "Research evidence names an unknown claim".to_string())?;
        if self.evidence.contains_key(&evidence.id) {
            return Err("Research evidence already exists".into());
        }
        match evidence.relation {
            EvidenceRelation::Supports => {
                claim.supporting_evidence_ids.insert(evidence.id.clone());
            }
            EvidenceRelation::Refutes => {
                claim.refuting_evidence_ids.insert(evidence.id.clone());
            }
            EvidenceRelation::ContextOnly => {}
        }
        self.evidence.insert(evidence.id.clone(), evidence);
        self.detect_contradictions();
        Ok(())
    }

    pub fn add_hypothesis(&mut self, hypothesis: ResearchHypothesis) -> Result<(), String> {
        validate_id(&hypothesis.id)?;
        validate_text("Research hypothesis", &hypothesis.statement)?;
        if hypothesis.confidence_milli > 1_000 {
            return Err("Hypothesis confidence must be 0-1000".into());
        }
        if hypothesis
            .disconfirming_evidence_ids
            .iter()
            .any(|id| !self.evidence.contains_key(id))
        {
            return Err("Hypothesis names unknown disconfirming evidence".into());
        }
        if self
            .hypotheses
            .insert(hypothesis.id.clone(), hypothesis)
            .is_some()
        {
            return Err("Research hypothesis already exists".into());
        }
        self.status = ResearchStatus::TestingHypotheses;
        Ok(())
    }

    pub fn add_lead(&mut self, lead: ResearchLead) -> Result<(), String> {
        validate_id(&lead.id)?;
        validate_text("Research lead", &lead.question)?;
        if lead.priority == 0 || lead.priority > 100 {
            return Err("Research lead priority must be 1-100".into());
        }
        if self.leads.insert(lead.id.clone(), lead).is_some() {
            return Err("Research lead already exists".into());
        }
        Ok(())
    }

    pub fn follow_lead(
        &mut self,
        lead_id: &str,
        summary: String,
        material: bool,
        now_unix_ms: u64,
    ) -> Result<(), String> {
        validate_text("Research lead result", &summary)?;
        self.leads
            .get_mut(lead_id)
            .ok_or_else(|| "Unknown research lead".to_string())?
            .followed = true;
        self.record_progress(ResearchProgress {
            phase: format!("lead:{lead_id}"),
            summary,
            material,
            recorded_at_unix_ms: now_unix_ms,
        });
        Ok(())
    }

    pub fn add_timeline_event(&mut self, event: TimelineEvent) -> Result<(), String> {
        validate_id(&event.id)?;
        validate_text("Research timeline event", &event.label)?;
        if event
            .evidence_ids
            .iter()
            .any(|id| !self.evidence.contains_key(id))
        {
            return Err("Research timeline event names unknown evidence".into());
        }
        if self.timeline.insert(event.id.clone(), event).is_some() {
            return Err("Research timeline event already exists".into());
        }
        Ok(())
    }

    pub fn resolve_contradiction(
        &mut self,
        contradiction_id: &str,
        resolution: String,
    ) -> Result<(), String> {
        validate_text("Research contradiction resolution", &resolution)?;
        self.contradictions
            .get_mut(contradiction_id)
            .ok_or_else(|| "Unknown research contradiction".to_string())?
            .resolution = Some(resolution);
        Ok(())
    }

    pub fn promote_claim(&mut self, claim_id: &str) -> Result<(), String> {
        let claim = self
            .claims
            .get(claim_id)
            .ok_or_else(|| "Unknown research claim".to_string())?;
        if !claim.refuting_evidence_ids.is_empty() {
            return Err("A contradicted claim cannot be established".into());
        }
        let independent_sources: BTreeSet<&str> = claim
            .supporting_evidence_ids
            .iter()
            .filter_map(|id| self.evidence.get(id))
            .map(|evidence| evidence.source_id.as_str())
            .collect();
        let authoritative = independent_sources.iter().any(|source_id| {
            self.sources.get(*source_id).is_some_and(|source| {
                source.reliability_milli >= 750
                    && matches!(
                        source.authority,
                        SourceAuthority::Primary | SourceAuthority::Official
                    )
            })
        });
        if independent_sources.len() < 2 || !authoritative {
            return Err(
                "Established claims require two independent sources including primary or official evidence"
                    .into(),
            );
        }
        self.claims
            .get_mut(claim_id)
            .expect("claim exists")
            .strength = ClaimStrength::Established;
        Ok(())
    }

    pub fn record_progress(&mut self, progress: ResearchProgress) {
        if progress.material {
            self.no_material_finding_rounds = 0;
        } else {
            self.no_material_finding_rounds = self.no_material_finding_rounds.saturating_add(1);
            if self.no_material_finding_rounds >= 3 {
                self.status = ResearchStatus::DiminishingReturns;
            }
        }
        self.updated_at_unix_ms = self.updated_at_unix_ms.max(progress.recorded_at_unix_ms);
        self.progress.push(progress);
    }

    pub fn select(&mut self, object_id: Option<String>) -> Result<(), String> {
        if let Some(id) = &object_id {
            let exists = self.sources.contains_key(id)
                || self.claims.contains_key(id)
                || self.hypotheses.contains_key(id)
                || self.timeline.contains_key(id)
                || self.contradictions.contains_key(id)
                || self.leads.contains_key(id);
            if !exists {
                return Err("Research selection names an unknown object".into());
            }
        }
        self.selected_object_id = object_id;
        Ok(())
    }

    pub fn conclude(
        &mut self,
        summary: String,
        supported_claim_ids: BTreeSet<String>,
        remaining_uncertainty: Vec<String>,
        now_unix_ms: u64,
    ) -> Result<(), String> {
        validate_text("Research conclusion", &summary)?;
        if supported_claim_ids.is_empty() {
            return Err("A research conclusion requires at least one supported claim".into());
        }
        if supported_claim_ids.iter().any(|id| {
            self.claims
                .get(id)
                .is_none_or(|claim| claim.supporting_evidence_ids.is_empty())
        }) {
            return Err("Conclusion references an unsupported claim".into());
        }
        if self.contradictions.values().any(|contradiction| {
            supported_claim_ids.contains(&contradiction.claim_id)
                && contradiction
                    .resolution
                    .as_deref()
                    .is_none_or(str::is_empty)
        }) {
            return Err("A conclusion cannot hide an unresolved contradiction".into());
        }
        self.conclusion = Some(ResearchConclusion {
            summary,
            supported_claim_ids,
            remaining_uncertainty,
            concluded_at_unix_ms: now_unix_ms,
        });
        self.status = ResearchStatus::Concluded;
        self.updated_at_unix_ms = now_unix_ms;
        Ok(())
    }

    fn detect_contradictions(&mut self) {
        for claim in self.claims.values() {
            for supporting in &claim.supporting_evidence_ids {
                for refuting in &claim.refuting_evidence_ids {
                    let id = format!("contradiction:{}:{}:{}", claim.id, supporting, refuting);
                    self.contradictions
                        .entry(id.clone())
                        .or_insert(ResearchContradiction {
                            id,
                            claim_id: claim.id.clone(),
                            supporting_evidence_id: supporting.clone(),
                            refuting_evidence_id: refuting.clone(),
                            resolution: None,
                        });
                }
            }
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        validate_id(&self.id)?;
        validate_text("Research objective", &self.objective)?;
        if self
            .claims
            .values()
            .any(|claim| claim.confidence_milli > 1_000)
            || self
                .sources
                .values()
                .any(|source| source.reliability_milli > 1_000)
        {
            return Err("Research scores must be 0-1000".into());
        }
        for evidence in self.evidence.values() {
            if !self.sources.contains_key(&evidence.source_id)
                || !self.claims.contains_key(&evidence.claim_id)
            {
                return Err("Research evidence has a broken reference".into());
            }
        }
        for claim in self.claims.values() {
            for evidence_id in &claim.supporting_evidence_ids {
                let evidence = self.evidence.get(evidence_id).ok_or_else(|| {
                    "Research claim names missing supporting evidence".to_string()
                })?;
                if evidence.claim_id != claim.id || evidence.relation != EvidenceRelation::Supports
                {
                    return Err("Research claim support relation is inconsistent".into());
                }
            }
            for evidence_id in &claim.refuting_evidence_ids {
                let evidence = self
                    .evidence
                    .get(evidence_id)
                    .ok_or_else(|| "Research claim names missing refuting evidence".to_string())?;
                if evidence.claim_id != claim.id || evidence.relation != EvidenceRelation::Refutes {
                    return Err("Research claim refutation relation is inconsistent".into());
                }
            }
        }
        if self.hypotheses.values().any(|hypothesis| {
            hypothesis.confidence_milli > 1_000
                || hypothesis
                    .disconfirming_evidence_ids
                    .iter()
                    .any(|id| !self.evidence.contains_key(id))
        }) {
            return Err("Research hypothesis has invalid confidence or evidence".into());
        }
        for contradiction in self.contradictions.values() {
            let support = self.evidence.get(&contradiction.supporting_evidence_id);
            let refutation = self.evidence.get(&contradiction.refuting_evidence_id);
            if support.is_none_or(|evidence| {
                evidence.claim_id != contradiction.claim_id
                    || evidence.relation != EvidenceRelation::Supports
            }) || refutation.is_none_or(|evidence| {
                evidence.claim_id != contradiction.claim_id
                    || evidence.relation != EvidenceRelation::Refutes
            }) {
                return Err("Research contradiction has broken evidence".into());
            }
        }
        if self.timeline.values().any(|event| {
            event
                .evidence_ids
                .iter()
                .any(|id| !self.evidence.contains_key(id))
        }) {
            return Err("Research timeline has broken evidence".into());
        }
        if self
            .leads
            .values()
            .any(|lead| lead.priority == 0 || lead.priority > 100)
        {
            return Err("Research lead priority must be 1-100".into());
        }
        if self.selected_object_id.as_ref().is_some_and(|id| {
            !self.sources.contains_key(id)
                && !self.claims.contains_key(id)
                && !self.evidence.contains_key(id)
                && !self.hypotheses.contains_key(id)
                && !self.timeline.contains_key(id)
                && !self.contradictions.contains_key(id)
                && !self.leads.contains_key(id)
        }) {
            return Err("Research selection names an unknown object".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchWorkspace {
    #[serde(default)]
    pub cases: BTreeMap<String, ResearchCase>,
    pub active_case_id: Option<String>,
    pub updated_at_unix_ms: u64,
}

impl ResearchWorkspace {
    pub fn add_case(&mut self, case: ResearchCase) -> Result<(), String> {
        case.validate()?;
        if self.cases.insert(case.id.clone(), case).is_some() {
            return Err("Research case already exists".into());
        }
        Ok(())
    }

    pub fn validate(&self) -> Result<(), String> {
        for case in self.cases.values() {
            case.validate()?;
        }
        if self
            .active_case_id
            .as_ref()
            .is_some_and(|id| !self.cases.contains_key(id))
        {
            return Err("Active research case does not exist".into());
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
        return Err("Research id must be a 1-180 character identifier".into());
    }
    Ok(())
}

fn validate_text(label: &str, value: &str) -> Result<(), String> {
    if value.trim().is_empty() || value.len() > 16_000 {
        return Err(format!("{label} must be 1-16000 characters"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(id: &str, authority: SourceAuthority) -> ResearchSource {
        ResearchSource {
            id: id.into(),
            title: id.into(),
            locator: format!("https://example.com/{id}"),
            publisher: id.into(),
            authority,
            reliability_milli: 900,
            published_at_unix_ms: Some(1),
            retrieved_at_unix_ms: 2,
        }
    }

    fn evidence(id: &str, source_id: &str, relation: EvidenceRelation) -> ResearchEvidence {
        ResearchEvidence {
            id: id.into(),
            source_id: source_id.into(),
            claim_id: "claim".into(),
            relation,
            summary: "Observed record".into(),
            observed_at_unix_ms: Some(1),
        }
    }

    #[test]
    fn weak_inference_cannot_become_a_hard_fact() {
        let mut case =
            ResearchCase::new("case", "What happened?", ResearchMode::Detective, None, 1).unwrap();
        case.add_source(source("secondary", SourceAuthority::UnverifiedSecondary))
            .unwrap();
        case.add_claim(ResearchClaim {
            id: "claim".into(),
            text: "The first explanation is correct".into(),
            strength: ClaimStrength::Inference,
            confidence_milli: 600,
            supporting_evidence_ids: BTreeSet::new(),
            refuting_evidence_ids: BTreeSet::new(),
        })
        .unwrap();
        case.add_evidence(evidence("e1", "secondary", EvidenceRelation::Supports))
            .unwrap();
        assert!(case.promote_claim("claim").is_err());
        assert_eq!(case.claims["claim"].strength, ClaimStrength::Inference);
    }

    #[test]
    fn detective_case_tracks_contradiction_and_diminishing_returns() {
        let mut case =
            ResearchCase::new("case", "Reconstruct it", ResearchMode::Detective, None, 1).unwrap();
        case.add_source(source("official", SourceAuthority::Official))
            .unwrap();
        case.add_source(source("primary", SourceAuthority::Primary))
            .unwrap();
        case.add_claim(ResearchClaim {
            id: "claim".into(),
            text: "The timestamps align".into(),
            strength: ClaimStrength::Observation,
            confidence_milli: 500,
            supporting_evidence_ids: BTreeSet::new(),
            refuting_evidence_ids: BTreeSet::new(),
        })
        .unwrap();
        case.add_evidence(evidence("support", "official", EvidenceRelation::Supports))
            .unwrap();
        case.add_evidence(evidence("refute", "primary", EvidenceRelation::Refutes))
            .unwrap();
        assert_eq!(case.contradictions.len(), 1);
        assert!(case.promote_claim("claim").is_err());
        for at in 2..=4 {
            case.record_progress(ResearchProgress {
                phase: "lead search".into(),
                summary: "No material new evidence".into(),
                material: false,
                recorded_at_unix_ms: at,
            });
        }
        assert_eq!(case.status, ResearchStatus::DiminishingReturns);
    }

    #[test]
    fn established_claim_requires_independent_authoritative_support() {
        let mut case =
            ResearchCase::new("case", "Cross-check", ResearchMode::Deep, None, 1).unwrap();
        case.add_source(source("official", SourceAuthority::Official))
            .unwrap();
        case.add_source(source("primary", SourceAuthority::Primary))
            .unwrap();
        case.add_claim(ResearchClaim {
            id: "claim".into(),
            text: "The event occurred".into(),
            strength: ClaimStrength::Observation,
            confidence_milli: 850,
            supporting_evidence_ids: BTreeSet::new(),
            refuting_evidence_ids: BTreeSet::new(),
        })
        .unwrap();
        case.add_evidence(evidence("e1", "official", EvidenceRelation::Supports))
            .unwrap();
        case.add_evidence(evidence("e2", "primary", EvidenceRelation::Supports))
            .unwrap();
        case.promote_claim("claim").unwrap();
        assert_eq!(case.claims["claim"].strength, ClaimStrength::Established);
    }

    #[test]
    fn context_only_sources_and_misleading_publication_dates_do_not_become_proof() {
        let mut case = ResearchCase::new(
            "case",
            "Reconstruct the actual sequence",
            ResearchMode::Detective,
            None,
            1,
        )
        .unwrap();
        let mut irrelevant = source("irrelevant", SourceAuthority::ReputableSecondary);
        irrelevant.published_at_unix_ms = Some(9_999_999);
        irrelevant.retrieved_at_unix_ms = 10;
        case.add_source(irrelevant).unwrap();
        case.add_claim(ResearchClaim {
            id: "claim".into(),
            text: "The failure preceded the deploy".into(),
            strength: ClaimStrength::Inference,
            confidence_milli: 400,
            supporting_evidence_ids: BTreeSet::new(),
            refuting_evidence_ids: BTreeSet::new(),
        })
        .unwrap();
        let mut context = evidence("context", "irrelevant", EvidenceRelation::ContextOnly);
        context.observed_at_unix_ms = Some(200);
        case.add_evidence(context).unwrap();
        case.add_timeline_event(TimelineEvent {
            id: "observed-event".into(),
            occurred_at_unix_ms: 200,
            label: "The event was directly observed at this time".into(),
            evidence_ids: BTreeSet::from(["context".into()]),
        })
        .unwrap();

        assert!(case.claims["claim"].supporting_evidence_ids.is_empty());
        assert_eq!(case.timeline["observed-event"].occurred_at_unix_ms, 200);
        assert_ne!(
            case.timeline["observed-event"].occurred_at_unix_ms,
            case.sources["irrelevant"].published_at_unix_ms.unwrap()
        );
        assert!(case.promote_claim("claim").is_err());
    }

    #[test]
    fn detective_loop_follows_leads_and_cannot_conclude_through_a_contradiction() {
        let mut case = ResearchCase::new(
            "case",
            "Follow the evidence",
            ResearchMode::Detective,
            None,
            1,
        )
        .unwrap();
        case.add_source(source("official", SourceAuthority::Official))
            .unwrap();
        case.add_source(source("primary", SourceAuthority::Primary))
            .unwrap();
        case.add_claim(ResearchClaim {
            id: "claim".into(),
            text: "The deploy caused the outage".into(),
            strength: ClaimStrength::Inference,
            confidence_milli: 600,
            supporting_evidence_ids: BTreeSet::new(),
            refuting_evidence_ids: BTreeSet::new(),
        })
        .unwrap();
        case.add_evidence(evidence("support", "official", EvidenceRelation::Supports))
            .unwrap();
        case.add_evidence(evidence("refute", "primary", EvidenceRelation::Refutes))
            .unwrap();
        case.add_hypothesis(ResearchHypothesis {
            id: "deploy-causation".into(),
            statement: "The deploy is causal rather than coincidental".into(),
            disposition: HypothesisDisposition::Open,
            confidence_milli: 500,
            predicted_observations: vec!["Errors begin after the deploy".into()],
            disconfirming_evidence_ids: BTreeSet::from(["refute".into()]),
        })
        .unwrap();
        case.add_lead(ResearchLead {
            id: "compare-timestamps".into(),
            question: "Compare provider and deployment timestamps".into(),
            priority: 90,
            followed: false,
        })
        .unwrap();
        case.follow_lead(
            "compare-timestamps",
            "The authoritative timestamp conflicts with the initial report".into(),
            true,
            5,
        )
        .unwrap();

        assert!(case.leads["compare-timestamps"].followed);
        assert_eq!(case.status, ResearchStatus::TestingHypotheses);
        assert!(
            case.conclude(
                "The deploy caused the outage".into(),
                BTreeSet::from(["claim".into()]),
                Vec::new(),
                6,
            )
            .is_err()
        );
        let contradiction_id = case.contradictions.keys().next().unwrap().clone();
        case.resolve_contradiction(
            &contradiction_id,
            "The primary source timestamp is authoritative; causation remains uncertain".into(),
        )
        .unwrap();
        case.conclude(
            "The deploy remains correlated, but causation is not established".into(),
            BTreeSet::from(["claim".into()]),
            vec!["Causation remains uncertain".into()],
            7,
        )
        .unwrap();
        assert_eq!(case.status, ResearchStatus::Concluded);
        assert_eq!(
            case.conclusion.unwrap().remaining_uncertainty,
            vec!["Causation remains uncertain"]
        );
    }
}
