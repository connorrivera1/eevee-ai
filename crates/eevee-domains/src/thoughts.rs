use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ThoughtOrigin {
    Conversation,
    AmbientConversation,
    BackgroundReasoning,
    WorkerResult,
    GoalExecution,
    ScreenObservation,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ThoughtStatus {
    Hypothesis,
    Confirmed,
    Disproven,
    Expired,
    Superseded,
    PromotedToMemory,
}

impl ThoughtStatus {
    pub fn is_active(self) -> bool {
        matches!(self, Self::Hypothesis | Self::Confirmed)
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ThoughtDelivery {
    Unspoken,
    Spoken,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum InterruptionValue {
    Low,
    Medium,
    High,
    Critical,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ThoughtSensitivity {
    Public,
    Internal,
    Private,
    SecretReference,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ThoughtRecord {
    pub id: String,
    pub workspace_id: Option<String>,
    pub project_id: Option<String>,
    pub goal_id: Option<String>,
    pub origin: ThoughtOrigin,
    pub subject: String,
    pub content: String,
    pub confidence_basis_points: u16,
    pub status: ThoughtStatus,
    pub delivery: ThoughtDelivery,
    pub interruption_value: InterruptionValue,
    pub sensitivity: ThoughtSensitivity,
    pub source_reference: String,
    #[serde(default)]
    pub evidence_references: BTreeSet<String>,
    pub created_at_unix_ms: u64,
    pub updated_at_unix_ms: u64,
    pub spoken_at_unix_ms: Option<u64>,
    pub expires_at_unix_ms: Option<u64>,
    pub superseded_by: Option<String>,
    pub promoted_memory_id: Option<String>,
}

impl ThoughtRecord {
    pub fn new(
        id: impl Into<String>,
        origin: ThoughtOrigin,
        subject: impl Into<String>,
        content: impl Into<String>,
        source_reference: impl Into<String>,
        now_unix_ms: u64,
    ) -> Result<Self, String> {
        let thought = Self {
            id: id.into(),
            workspace_id: None,
            project_id: None,
            goal_id: None,
            origin,
            subject: subject.into(),
            content: content.into(),
            confidence_basis_points: 5_000,
            status: ThoughtStatus::Hypothesis,
            delivery: ThoughtDelivery::Unspoken,
            interruption_value: InterruptionValue::Low,
            sensitivity: ThoughtSensitivity::Private,
            source_reference: source_reference.into(),
            evidence_references: BTreeSet::new(),
            created_at_unix_ms: now_unix_ms,
            updated_at_unix_ms: now_unix_ms,
            spoken_at_unix_ms: None,
            expires_at_unix_ms: None,
            superseded_by: None,
            promoted_memory_id: None,
        };
        thought.validate()?;
        Ok(thought)
    }

    pub fn validate(&self) -> Result<(), String> {
        validate_id("thought id", &self.id)?;
        for (label, value) in [
            ("workspace id", self.workspace_id.as_deref()),
            ("project id", self.project_id.as_deref()),
            ("goal id", self.goal_id.as_deref()),
            ("superseding thought id", self.superseded_by.as_deref()),
            ("promoted memory id", self.promoted_memory_id.as_deref()),
        ] {
            if let Some(value) = value {
                validate_id(label, value)?;
            }
        }
        validate_text("thought subject", &self.subject, 320)?;
        validate_text("thought content", &self.content, 32_000)?;
        validate_text("thought source reference", &self.source_reference, 1_024)?;
        if self.confidence_basis_points > 10_000 {
            return Err("Thought confidence cannot exceed 10000 basis points".into());
        }
        if self.updated_at_unix_ms < self.created_at_unix_ms {
            return Err("Thought timestamps cannot move backwards".into());
        }
        if self
            .expires_at_unix_ms
            .is_some_and(|expires| expires <= self.created_at_unix_ms)
        {
            return Err("Thought expiry must be after creation".into());
        }
        match self.delivery {
            ThoughtDelivery::Unspoken if self.spoken_at_unix_ms.is_some() => {
                return Err("An unspoken thought cannot have a spoken timestamp".into());
            }
            ThoughtDelivery::Spoken => {
                let spoken_at = self
                    .spoken_at_unix_ms
                    .ok_or_else(|| "A spoken thought requires a timestamp".to_string())?;
                if spoken_at < self.created_at_unix_ms || spoken_at > self.updated_at_unix_ms {
                    return Err("Thought spoken timestamp is outside its lifecycle".into());
                }
            }
            ThoughtDelivery::Unspoken => {}
        }
        if self.evidence_references.len() > 64 {
            return Err("A thought cannot retain more than 64 evidence references".into());
        }
        for reference in &self.evidence_references {
            validate_text("thought evidence reference", reference, 1_024)?;
        }
        match self.status {
            ThoughtStatus::Confirmed | ThoughtStatus::Disproven
                if self.evidence_references.is_empty() =>
            {
                return Err("Confirmed or disproven thoughts require evidence".into());
            }
            ThoughtStatus::Expired
                if self
                    .expires_at_unix_ms
                    .is_none_or(|expires| expires > self.updated_at_unix_ms) =>
            {
                return Err("Expired thought status requires a reached expiry".into());
            }
            ThoughtStatus::Superseded if self.superseded_by.is_none() => {
                return Err("Superseded thought status requires its replacement".into());
            }
            ThoughtStatus::PromotedToMemory if self.promoted_memory_id.is_none() => {
                return Err("Promoted thought status requires the durable memory id".into());
            }
            _ => {}
        }
        if self.superseded_by.as_deref() == Some(self.id.as_str()) {
            return Err("A thought cannot supersede itself".into());
        }
        if self.status != ThoughtStatus::Superseded && self.superseded_by.is_some() {
            return Err("Only a superseded thought may name a replacement".into());
        }
        if self.status != ThoughtStatus::PromotedToMemory && self.promoted_memory_id.is_some() {
            return Err("Only a promoted thought may name a durable memory".into());
        }
        Ok(())
    }

    fn is_expired_at(&self, now_unix_ms: u64) -> bool {
        self.status == ThoughtStatus::Expired
            || self
                .expires_at_unix_ms
                .is_some_and(|expires| expires <= now_unix_ms)
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ThoughtQuery {
    pub text: String,
    pub workspace_id: Option<String>,
    pub project_id: Option<String>,
    pub include_spoken: bool,
    pub minimum_confidence_basis_points: u16,
    pub maximum_sensitivity: ThoughtSensitivity,
    pub limit: usize,
    pub now_unix_ms: u64,
}

impl ThoughtQuery {
    pub fn validate(&self) -> Result<(), String> {
        if self.text.len() > 8_000 {
            return Err("Thought query is too large".into());
        }
        if self.minimum_confidence_basis_points > 10_000 || !(1..=20).contains(&self.limit) {
            return Err("Thought query confidence or result limit is invalid".into());
        }
        if let Some(workspace_id) = &self.workspace_id {
            validate_id("workspace id", workspace_id)?;
        }
        if let Some(project_id) = &self.project_id {
            validate_id("project id", project_id)?;
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ThoughtRepository {
    #[serde(default)]
    records: BTreeMap<String, ThoughtRecord>,
    pub updated_at_unix_ms: u64,
}

impl ThoughtRepository {
    pub fn record(&mut self, thought: ThoughtRecord) -> Result<(), String> {
        thought.validate()?;
        if self.records.contains_key(&thought.id) {
            return Err(format!("Thought '{}' already exists", thought.id));
        }
        self.updated_at_unix_ms = self.updated_at_unix_ms.max(thought.updated_at_unix_ms);
        self.records.insert(thought.id.clone(), thought);
        Ok(())
    }

    pub fn get(&self, id: &str) -> Option<&ThoughtRecord> {
        self.records.get(id)
    }

    pub fn records(&self) -> impl Iterator<Item = &ThoughtRecord> {
        self.records.values()
    }

    pub fn mark_spoken(&mut self, id: &str, now_unix_ms: u64) -> Result<(), String> {
        let thought = self.active_mut(id, now_unix_ms)?;
        thought.delivery = ThoughtDelivery::Spoken;
        thought.spoken_at_unix_ms = Some(now_unix_ms);
        thought.updated_at_unix_ms = now_unix_ms;
        thought.validate()?;
        self.updated_at_unix_ms = self.updated_at_unix_ms.max(now_unix_ms);
        Ok(())
    }

    pub fn confirm(
        &mut self,
        id: &str,
        evidence_reference: impl Into<String>,
        now_unix_ms: u64,
    ) -> Result<(), String> {
        let evidence_reference = evidence_reference.into();
        validate_text("thought evidence reference", &evidence_reference, 1_024)?;
        let thought = self.active_mut(id, now_unix_ms)?;
        thought.status = ThoughtStatus::Confirmed;
        thought.evidence_references.insert(evidence_reference);
        thought.updated_at_unix_ms = now_unix_ms;
        thought.validate()?;
        self.updated_at_unix_ms = self.updated_at_unix_ms.max(now_unix_ms);
        Ok(())
    }

    pub fn disprove(
        &mut self,
        id: &str,
        evidence_reference: impl Into<String>,
        now_unix_ms: u64,
    ) -> Result<(), String> {
        let evidence_reference = evidence_reference.into();
        validate_text("thought evidence reference", &evidence_reference, 1_024)?;
        let thought = self.active_mut(id, now_unix_ms)?;
        thought.status = ThoughtStatus::Disproven;
        thought.evidence_references.insert(evidence_reference);
        thought.updated_at_unix_ms = now_unix_ms;
        thought.validate()?;
        self.updated_at_unix_ms = self.updated_at_unix_ms.max(now_unix_ms);
        Ok(())
    }

    pub fn supersede(
        &mut self,
        id: &str,
        replacement_id: &str,
        now_unix_ms: u64,
    ) -> Result<(), String> {
        validate_id("replacement thought id", replacement_id)?;
        if id == replacement_id || !self.records.contains_key(replacement_id) {
            return Err("A superseding thought must be a different existing thought".into());
        }
        let thought = self.active_mut(id, now_unix_ms)?;
        thought.status = ThoughtStatus::Superseded;
        thought.superseded_by = Some(replacement_id.into());
        thought.updated_at_unix_ms = now_unix_ms;
        thought.validate()?;
        self.updated_at_unix_ms = self.updated_at_unix_ms.max(now_unix_ms);
        Ok(())
    }

    pub fn promote_to_memory(
        &mut self,
        id: &str,
        memory_id: &str,
        now_unix_ms: u64,
    ) -> Result<(), String> {
        validate_id("memory id", memory_id)?;
        let thought = self
            .records
            .get_mut(id)
            .ok_or_else(|| format!("Unknown thought '{id}'"))?;
        if thought.status != ThoughtStatus::Confirmed {
            return Err("Only a confirmed thought can be promoted to durable memory".into());
        }
        if now_unix_ms < thought.updated_at_unix_ms || thought.is_expired_at(now_unix_ms) {
            return Err("A stale or expired thought cannot be promoted".into());
        }
        thought.status = ThoughtStatus::PromotedToMemory;
        thought.promoted_memory_id = Some(memory_id.into());
        thought.updated_at_unix_ms = now_unix_ms;
        thought.validate()?;
        self.updated_at_unix_ms = self.updated_at_unix_ms.max(now_unix_ms);
        Ok(())
    }

    pub fn expire_due(&mut self, now_unix_ms: u64) -> usize {
        let mut expired = 0;
        for thought in self.records.values_mut() {
            if thought.status.is_active()
                && thought
                    .expires_at_unix_ms
                    .is_some_and(|expires| expires <= now_unix_ms)
            {
                thought.status = ThoughtStatus::Expired;
                thought.updated_at_unix_ms = thought.updated_at_unix_ms.max(now_unix_ms);
                expired += 1;
            }
        }
        if expired > 0 {
            self.updated_at_unix_ms = self.updated_at_unix_ms.max(now_unix_ms);
        }
        expired
    }

    pub fn relevant(&self, query: &ThoughtQuery) -> Result<Vec<ThoughtRecord>, String> {
        query.validate()?;
        let query_terms = terms(&query.text);
        let generic_opinion_request = asks_for_opinion(&query.text);
        let mut candidates = self
            .records
            .values()
            .filter(|thought| {
                thought.status.is_active() && !thought.is_expired_at(query.now_unix_ms)
            })
            .filter(|thought| query.include_spoken || thought.delivery == ThoughtDelivery::Unspoken)
            .filter(|thought| {
                thought.confidence_basis_points >= query.minimum_confidence_basis_points
            })
            .filter(|thought| thought.sensitivity <= query.maximum_sensitivity)
            .filter(|thought| {
                thought
                    .workspace_id
                    .as_deref()
                    .is_none_or(|workspace| query.workspace_id.as_deref() == Some(workspace))
            })
            .filter(|thought| {
                thought
                    .project_id
                    .as_deref()
                    .is_none_or(|project| query.project_id.as_deref() == Some(project))
            })
            .filter_map(|thought| {
                let thought_terms = terms(&format!("{} {}", thought.subject, thought.content));
                let overlap = query_terms.intersection(&thought_terms).count();
                if !generic_opinion_request && (query_terms.is_empty() || overlap == 0) {
                    return None;
                }
                let status_score = usize::from(thought.status == ThoughtStatus::Confirmed);
                let interruption_score = thought.interruption_value as usize;
                Some((
                    (
                        Reverse(overlap),
                        Reverse(status_score),
                        Reverse(interruption_score),
                        Reverse(thought.confidence_basis_points),
                        Reverse(thought.updated_at_unix_ms),
                        thought.id.clone(),
                    ),
                    thought.clone(),
                ))
            })
            .collect::<Vec<_>>();
        candidates.sort_by(|left, right| left.0.cmp(&right.0));
        Ok(candidates
            .into_iter()
            .take(query.limit)
            .map(|(_, thought)| thought)
            .collect())
    }

    pub fn validate(&self) -> Result<(), String> {
        for (id, thought) in &self.records {
            if id != &thought.id {
                return Err("Thought repository key does not match its record id".into());
            }
            thought.validate()?;
            if let Some(replacement) = &thought.superseded_by
                && !self.records.contains_key(replacement)
            {
                return Err("Superseded thought references an unknown replacement".into());
            }
        }
        Ok(())
    }

    fn active_mut(&mut self, id: &str, now_unix_ms: u64) -> Result<&mut ThoughtRecord, String> {
        let thought = self
            .records
            .get_mut(id)
            .ok_or_else(|| format!("Unknown thought '{id}'"))?;
        if now_unix_ms < thought.updated_at_unix_ms {
            return Err("Thought updates cannot move backwards".into());
        }
        if !thought.status.is_active() || thought.is_expired_at(now_unix_ms) {
            return Err("Only an active, unexpired thought can change this way".into());
        }
        Ok(thought)
    }
}

fn asks_for_opinion(value: &str) -> bool {
    let normalized = value
        .to_ascii_lowercase()
        .replace(|character: char| !character.is_ascii_alphanumeric(), " ");
    [
        "what do you think",
        "what are you thinking",
        "your opinion",
        "your take",
        "any thoughts",
        "eevee",
    ]
    .iter()
    .any(|needle| {
        normalized
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .contains(needle)
    })
}

fn terms(value: &str) -> BTreeSet<String> {
    value
        .split(|character: char| !character.is_ascii_alphanumeric())
        .filter(|term| term.len() >= 3)
        .map(str::to_ascii_lowercase)
        .filter(|term| {
            !matches!(
                term.as_str(),
                "the" | "and" | "for" | "this" | "that" | "what" | "you" | "your"
            )
        })
        .collect()
}

fn validate_id(label: &str, value: &str) -> Result<(), String> {
    if value.is_empty()
        || value.len() > 160
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_' | b':'))
    {
        return Err(format!("{label} must be a 1-160 character identifier"));
    }
    Ok(())
}

fn validate_text(label: &str, value: &str, maximum: usize) -> Result<(), String> {
    if value.trim().is_empty() || value.len() > maximum {
        return Err(format!("{label} must be 1-{maximum} characters"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn thought(id: &str, subject: &str, now: u64) -> ThoughtRecord {
        let mut thought = ThoughtRecord::new(
            id,
            ThoughtOrigin::BackgroundReasoning,
            subject,
            "Webhook invalidation should retain a TTL fallback.",
            "worker:research-1",
            now,
        )
        .unwrap();
        thought.workspace_id = Some("workspace.meridian".into());
        thought.project_id = Some("project.meridian".into());
        thought.confidence_basis_points = 8_400;
        thought.expires_at_unix_ms = Some(now + 10_000);
        thought
    }

    fn query(text: &str, now: u64) -> ThoughtQuery {
        ThoughtQuery {
            text: text.into(),
            workspace_id: Some("workspace.meridian".into()),
            project_id: Some("project.meridian".into()),
            include_spoken: false,
            minimum_confidence_basis_points: 0,
            maximum_sensitivity: ThoughtSensitivity::Private,
            limit: 5,
            now_unix_ms: now,
        }
    }

    #[test]
    fn unspoken_worker_thought_is_retrieved_for_a_later_opinion_request() {
        let mut repository = ThoughtRepository::default();
        repository
            .record(thought("thought-1", "Meridian caching architecture", 100))
            .unwrap();

        let found = repository
            .relevant(&query("Eevee, what do you think?", 101))
            .unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].id, "thought-1");
        assert_eq!(found[0].delivery, ThoughtDelivery::Unspoken);
    }

    #[test]
    fn spoken_expired_and_disproven_thoughts_do_not_reappear() {
        let mut repository = ThoughtRepository::default();
        repository
            .record(thought("thought-spoken", "Caching", 100))
            .unwrap();
        repository.mark_spoken("thought-spoken", 101).unwrap();
        assert!(
            repository
                .relevant(&query("any thoughts", 102))
                .unwrap()
                .is_empty()
        );

        repository
            .record(thought("thought-expired", "Caching", 200))
            .unwrap();
        assert_eq!(repository.expire_due(10_201), 2);
        assert!(
            repository
                .relevant(&query("any thoughts", 10_201))
                .unwrap()
                .is_empty()
        );

        repository
            .record(thought("thought-disproven", "Caching", 20_000))
            .unwrap();
        repository
            .disprove("thought-disproven", "test:cache-miss", 20_001)
            .unwrap();
        assert!(
            repository
                .relevant(&query("any thoughts", 20_002))
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn only_confirmed_evidence_backed_thoughts_can_be_promoted() {
        let mut repository = ThoughtRepository::default();
        repository
            .record(thought("thought-1", "Caching", 100))
            .unwrap();
        assert!(
            repository
                .promote_to_memory("thought-1", "memory-1", 101)
                .is_err()
        );
        repository
            .confirm("thought-1", "test:ttl-fallback", 101)
            .unwrap();
        repository
            .promote_to_memory("thought-1", "memory-1", 102)
            .unwrap();
        assert_eq!(
            repository.get("thought-1").unwrap().status,
            ThoughtStatus::PromotedToMemory
        );
    }

    #[test]
    fn thought_repository_round_trips_without_model_or_worker_state() {
        let mut repository = ThoughtRepository::default();
        repository
            .record(thought("thought-1", "Caching", 100))
            .unwrap();
        let json = serde_json::to_string(&repository).unwrap();
        let restored: ThoughtRepository = serde_json::from_str(&json).unwrap();
        restored.validate().unwrap();
        assert_eq!(restored, repository);
    }
}
