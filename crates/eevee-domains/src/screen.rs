use std::collections::{BTreeMap, BTreeSet, VecDeque};

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ObservationSource {
    ScreenCaptureKit,
    Accessibility,
    BrowserDom,
    ApplicationApi,
    OnDemandVision,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct NormalizedRect {
    pub x_milli: u16,
    pub y_milli: u16,
    pub width_milli: u16,
    pub height_milli: u16,
}

impl NormalizedRect {
    pub fn validate(&self) -> Result<(), String> {
        if self.x_milli > 1_000
            || self.y_milli > 1_000
            || self.width_milli > 1_000
            || self.height_milli > 1_000
            || u32::from(self.x_milli) + u32::from(self.width_milli) > 1_000
            || u32::from(self.y_milli) + u32::from(self.height_milli) > 1_000
        {
            return Err("Screen coordinates must be normalized to 0-1000".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ScreenObject {
    pub id: String,
    pub role: String,
    pub label: String,
    pub value_summary: Option<String>,
    pub bounds: Option<NormalizedRect>,
    pub actionable: bool,
    pub sensitive: bool,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SemanticScreenObservation {
    pub id: String,
    pub application_id: String,
    pub window_id: String,
    pub title: String,
    pub source_ids: BTreeSet<ObservationSource>,
    pub objects: BTreeMap<String, ScreenObject>,
    pub selected_object_ids: BTreeSet<String>,
    pub semantic_digest: String,
    pub raw_frame_retained: bool,
    pub observed_at_unix_ms: u64,
}

impl SemanticScreenObservation {
    pub fn validate(&self) -> Result<(), String> {
        validate_id(&self.id)?;
        if self.source_ids.is_empty() {
            return Err("Screen observation requires at least one source".into());
        }
        if self.raw_frame_retained {
            return Err("Raw frames must remain ephemeral in semantic screen state".into());
        }
        for (id, object) in &self.objects {
            if id != &object.id {
                return Err("Screen object key does not match id".into());
            }
            if let Some(bounds) = &object.bounds {
                bounds.validate()?;
            }
        }
        if self
            .selected_object_ids
            .iter()
            .any(|id| !self.objects.contains_key(id))
        {
            return Err("Screen selection names an unknown object".into());
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ScreenChangeTrigger {
    ApplicationChanged,
    WindowChanged,
    SelectionChanged,
    SemanticContentChanged,
    ActionableObjectChanged,
    NoMaterialChange,
}

pub fn compare_observations(
    previous: &SemanticScreenObservation,
    current: &SemanticScreenObservation,
) -> ScreenChangeTrigger {
    if previous.application_id != current.application_id {
        ScreenChangeTrigger::ApplicationChanged
    } else if previous.window_id != current.window_id {
        ScreenChangeTrigger::WindowChanged
    } else if previous.selected_object_ids != current.selected_object_ids {
        ScreenChangeTrigger::SelectionChanged
    } else if previous.semantic_digest != current.semantic_digest {
        let previous_actions: BTreeSet<_> = previous
            .objects
            .values()
            .filter(|object| object.actionable)
            .map(|object| &object.id)
            .collect();
        let current_actions: BTreeSet<_> = current
            .objects
            .values()
            .filter(|object| object.actionable)
            .map(|object| &object.id)
            .collect();
        if previous_actions != current_actions {
            ScreenChangeTrigger::ActionableObjectChanged
        } else {
            ScreenChangeTrigger::SemanticContentChanged
        }
    } else {
        ScreenChangeTrigger::NoMaterialChange
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ComputerActionRisk {
    ReadOnly,
    Reversible,
    ExternalWrite,
    Destructive,
    Financial,
    SecuritySensitive,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ComputerActionContract {
    pub operation_id: String,
    pub objective: String,
    pub target_application_id: String,
    pub target_object_id: Option<String>,
    pub risk: ComputerActionRisk,
    pub required_preconditions: Vec<String>,
    pub expected_postconditions: Vec<String>,
    pub authorization_id: Option<String>,
    pub idempotency_key: Option<String>,
    pub issued_from_observation_id: String,
}

impl ComputerActionContract {
    pub fn validate(&self) -> Result<(), String> {
        validate_id(&self.operation_id)?;
        if self.objective.trim().is_empty()
            || self.required_preconditions.is_empty()
            || self.expected_postconditions.is_empty()
        {
            return Err(
                "Computer action requires objective, preconditions, and postconditions".into(),
            );
        }
        if !matches!(
            self.risk,
            ComputerActionRisk::ReadOnly | ComputerActionRisk::Reversible
        ) && (self.authorization_id.is_none() || self.idempotency_key.is_none())
        {
            return Err(
                "Consequential computer action requires authorization and idempotency".into(),
            );
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ComputerActionAttempt {
    pub operation_id: String,
    pub action_signature: String,
    pub pre_observation_id: String,
    pub post_observation_id: Option<String>,
    pub semantic_changed: bool,
    pub error_code: Option<String>,
    pub attempted_at_unix_ms: u64,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StuckDisposition {
    Continue,
    RequireFreshObservation,
    ChangeStrategy,
    Escalate,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct StuckDetector {
    pub max_identical_attempts: usize,
    pub max_no_change_attempts: usize,
    pub fresh_observation_required: bool,
    pub attempts: VecDeque<ComputerActionAttempt>,
}

impl Default for StuckDetector {
    fn default() -> Self {
        Self {
            max_identical_attempts: 2,
            max_no_change_attempts: 2,
            fresh_observation_required: false,
            attempts: VecDeque::new(),
        }
    }
}

impl StuckDetector {
    pub fn observe_attempt(&mut self, attempt: ComputerActionAttempt) -> StuckDisposition {
        self.attempts.push_back(attempt);
        while self.attempts.len() > 16 {
            self.attempts.pop_front();
        }
        let latest = self.attempts.back().expect("attempt just inserted");
        let identical = self
            .attempts
            .iter()
            .rev()
            .take_while(|attempt| attempt.action_signature == latest.action_signature)
            .count();
        let no_change = self
            .attempts
            .iter()
            .rev()
            .take_while(|attempt| !attempt.semantic_changed)
            .count();
        if identical >= self.max_identical_attempts || no_change >= self.max_no_change_attempts {
            self.fresh_observation_required = true;
            if identical > self.max_identical_attempts {
                StuckDisposition::ChangeStrategy
            } else {
                StuckDisposition::RequireFreshObservation
            }
        } else {
            StuckDisposition::Continue
        }
    }

    pub fn accept_fresh_observation(&mut self, observation_id: &str) -> Result<(), String> {
        validate_id(observation_id)?;
        if self
            .attempts
            .back()
            .is_some_and(|attempt| attempt.pre_observation_id == observation_id)
        {
            return Err("Recovery observation must be fresher than the failed attempt".into());
        }
        self.fresh_observation_required = false;
        Ok(())
    }
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ScreenWorldState {
    pub current: Option<SemanticScreenObservation>,
    #[serde(default)]
    pub semantic_history: VecDeque<SemanticScreenObservation>,
    pub updated_at_unix_ms: u64,
}

impl ScreenWorldState {
    pub fn observe(
        &mut self,
        observation: SemanticScreenObservation,
    ) -> Result<ScreenChangeTrigger, String> {
        observation.validate()?;
        let trigger = self
            .current
            .as_ref()
            .map_or(ScreenChangeTrigger::ApplicationChanged, |previous| {
                compare_observations(previous, &observation)
            });
        if let Some(previous) = self.current.replace(observation.clone()) {
            self.semantic_history.push_back(previous);
        }
        while self.semantic_history.len() > 32 {
            self.semantic_history.pop_front();
        }
        self.updated_at_unix_ms = observation.observed_at_unix_ms;
        Ok(trigger)
    }

    pub fn validate(&self) -> Result<(), String> {
        if let Some(current) = &self.current {
            current.validate()?;
        }
        for observation in &self.semantic_history {
            observation.validate()?;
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
        return Err("Screen id must be a 1-180 character identifier".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semantic_state_rejects_retained_raw_frames() {
        let observation = SemanticScreenObservation {
            id: "observation-1".into(),
            application_id: "app".into(),
            window_id: "window".into(),
            title: "Window".into(),
            source_ids: BTreeSet::from([ObservationSource::ScreenCaptureKit]),
            objects: BTreeMap::new(),
            selected_object_ids: BTreeSet::new(),
            semantic_digest: "digest".into(),
            raw_frame_retained: true,
            observed_at_unix_ms: 1,
        };
        assert!(observation.validate().is_err());
    }

    #[test]
    fn repeated_action_without_change_demands_fresh_observation_and_strategy_change() {
        let mut detector = StuckDetector::default();
        let attempt = |id: &str| ComputerActionAttempt {
            operation_id: id.into(),
            action_signature: "click:save".into(),
            pre_observation_id: "observation-1".into(),
            post_observation_id: Some("observation-1".into()),
            semantic_changed: false,
            error_code: None,
            attempted_at_unix_ms: 1,
        };
        assert_eq!(
            detector.observe_attempt(attempt("one")),
            StuckDisposition::Continue
        );
        assert_eq!(
            detector.observe_attempt(attempt("two")),
            StuckDisposition::RequireFreshObservation
        );
        assert_eq!(
            detector.observe_attempt(attempt("three")),
            StuckDisposition::ChangeStrategy
        );
        assert!(detector.fresh_observation_required);
        assert!(detector.accept_fresh_observation("observation-1").is_err());
        detector.accept_fresh_observation("observation-2").unwrap();
    }
}
