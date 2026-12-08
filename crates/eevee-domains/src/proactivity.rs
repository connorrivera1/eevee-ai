use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ProactiveImportance {
    Low,
    Medium,
    High,
    Critical,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ProactiveTrigger {
    StuckAssistance,
    DeadlineApproaching,
    AppointmentApproaching,
    ImportantMessage,
    WorkerCompleted,
    WorkerStalled,
    ResearchDiscovery,
    MeridianIncident,
    RankForgeFailure,
    UnusualScreenState,
    IdleProjectDeadline,
    HighValueOpportunity,
    ScheduledBrief,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ProactiveCandidate {
    pub id: String,
    pub trigger: ProactiveTrigger,
    pub importance: ProactiveImportance,
    pub confidence_milli: u16,
    pub value_milli: u16,
    pub interruption_cost_milli: u16,
    pub workspace_id: Option<String>,
    pub context: BTreeMap<String, String>,
    pub suggested_message_facts: Vec<String>,
    pub created_at_unix_ms: u64,
    pub expires_at_unix_ms: u64,
}

impl ProactiveCandidate {
    pub fn validate(&self) -> Result<(), String> {
        validate_id(&self.id)?;
        if self.confidence_milli > 1_000
            || self.value_milli > 1_000
            || self.interruption_cost_milli > 1_000
        {
            return Err("Proactivity scores must be 0-1000".into());
        }
        if self.expires_at_unix_ms <= self.created_at_unix_ms {
            return Err("Proactivity candidate must expire after creation".into());
        }
        Ok(())
    }

    pub fn score(&self) -> i32 {
        let importance = match self.importance {
            ProactiveImportance::Low => 0,
            ProactiveImportance::Medium => 100,
            ProactiveImportance::High => 250,
            ProactiveImportance::Critical => 500,
        };
        importance + i32::from(self.confidence_milli) + i32::from(self.value_milli)
            - i32::from(self.interruption_cost_milli)
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ProactivityPolicy {
    pub enabled: bool,
    pub minimum_confidence_milli: u16,
    pub minimum_score: i32,
    pub quiet_hours_start_minute: u16,
    pub quiet_hours_end_minute: u16,
    pub allow_critical_during_quiet_hours: bool,
    pub minimum_repeat_interval_ms: u64,
}

impl Default for ProactivityPolicy {
    fn default() -> Self {
        Self {
            enabled: true,
            minimum_confidence_milli: 800,
            minimum_score: 1_000,
            quiet_hours_start_minute: 22 * 60,
            quiet_hours_end_minute: 8 * 60,
            allow_critical_during_quiet_hours: true,
            minimum_repeat_interval_ms: 3_600_000,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ProactivityDecision {
    Deliver,
    DeferQuietHours,
    SuppressLowConfidence,
    SuppressLowValue,
    SuppressDuplicate,
    SuppressExpired,
    Disabled,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ProactivityState {
    pub policy: ProactivityPolicy,
    #[serde(default)]
    pub candidates: BTreeMap<String, ProactiveCandidate>,
    #[serde(default)]
    pub last_delivered_by_trigger: BTreeMap<ProactiveTrigger, u64>,
    pub updated_at_unix_ms: u64,
}

impl ProactivityState {
    pub fn evaluate(
        &self,
        candidate: &ProactiveCandidate,
        now_unix_ms: u64,
        local_minute_of_day: u16,
    ) -> Result<ProactivityDecision, String> {
        candidate.validate()?;
        if !self.policy.enabled {
            return Ok(ProactivityDecision::Disabled);
        }
        if now_unix_ms >= candidate.expires_at_unix_ms {
            return Ok(ProactivityDecision::SuppressExpired);
        }
        if candidate.confidence_milli < self.policy.minimum_confidence_milli {
            return Ok(ProactivityDecision::SuppressLowConfidence);
        }
        if candidate.score() < self.policy.minimum_score {
            return Ok(ProactivityDecision::SuppressLowValue);
        }
        if self
            .last_delivered_by_trigger
            .get(&candidate.trigger)
            .is_some_and(|last| {
                now_unix_ms.saturating_sub(*last) < self.policy.minimum_repeat_interval_ms
            })
        {
            return Ok(ProactivityDecision::SuppressDuplicate);
        }
        let quiet = in_wrapped_window(
            local_minute_of_day,
            self.policy.quiet_hours_start_minute,
            self.policy.quiet_hours_end_minute,
        );
        if quiet
            && !(candidate.importance == ProactiveImportance::Critical
                && self.policy.allow_critical_during_quiet_hours)
        {
            return Ok(ProactivityDecision::DeferQuietHours);
        }
        Ok(ProactivityDecision::Deliver)
    }

    pub fn record_delivery(&mut self, candidate: ProactiveCandidate, now_unix_ms: u64) {
        self.last_delivered_by_trigger
            .insert(candidate.trigger, now_unix_ms);
        self.candidates.insert(candidate.id.clone(), candidate);
        self.updated_at_unix_ms = self.updated_at_unix_ms.max(now_unix_ms);
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.policy.minimum_confidence_milli > 1_000
            || self.policy.quiet_hours_start_minute >= 1_440
            || self.policy.quiet_hours_end_minute >= 1_440
        {
            return Err("Invalid proactivity policy".into());
        }
        for candidate in self.candidates.values() {
            candidate.validate()?;
        }
        Ok(())
    }
}

fn in_wrapped_window(minute: u16, start: u16, end: u16) -> bool {
    if start == end {
        return false;
    }
    if start < end {
        minute >= start && minute < end
    } else {
        minute >= start || minute < end
    }
}

fn validate_id(value: &str) -> Result<(), String> {
    if value.is_empty()
        || value.len() > 180
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_' | b':'))
    {
        return Err("Proactivity id must be a 1-180 character identifier".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn candidate(importance: ProactiveImportance, confidence: u16) -> ProactiveCandidate {
        ProactiveCandidate {
            id: "candidate-1".into(),
            trigger: ProactiveTrigger::WorkerCompleted,
            importance,
            confidence_milli: confidence,
            value_milli: 900,
            interruption_cost_milli: 100,
            workspace_id: Some("Meridian".into()),
            context: BTreeMap::new(),
            suggested_message_facts: vec!["Verification passed".into()],
            created_at_unix_ms: 1,
            expires_at_unix_ms: 10_000,
        }
    }

    #[test]
    fn conservative_policy_suppresses_noise_and_respects_quiet_hours() {
        let state = ProactivityState::default();
        assert_eq!(
            state
                .evaluate(&candidate(ProactiveImportance::Low, 400), 2, 12 * 60)
                .unwrap(),
            ProactivityDecision::SuppressLowConfidence
        );
        assert_eq!(
            state
                .evaluate(&candidate(ProactiveImportance::High, 900), 2, 23 * 60)
                .unwrap(),
            ProactivityDecision::DeferQuietHours
        );
        assert_eq!(
            state
                .evaluate(&candidate(ProactiveImportance::Critical, 900), 2, 23 * 60)
                .unwrap(),
            ProactivityDecision::Deliver
        );
    }
}
