use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::{
    CapabilityId, FailureEntryId, ProjectId, validate_identifier, validate_nonempty_bounded,
};

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FailureCategory {
    Input,
    Permission,
    Dependency,
    Environment,
    ToolUnavailable,
    Network,
    Authentication,
    ApplicationState,
    Verification,
    Timeout,
    Interrupted,
    Cancelled,
    ResourcePressure,
    Unknown,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct FailureEntry {
    pub id: FailureEntryId,
    pub goal_id: String,
    #[serde(default)]
    pub step_id: Option<String>,
    #[serde(default)]
    pub project_id: Option<ProjectId>,
    #[serde(default)]
    pub capability_id: Option<CapabilityId>,
    #[serde(default)]
    pub tool_id: Option<String>,
    pub category: FailureCategory,
    pub code: String,
    pub message: String,
    pub failed_approach_fingerprint: String,
    #[serde(default)]
    pub root_cause: Option<String>,
    #[serde(default)]
    pub strategy_change: Option<String>,
    #[serde(default)]
    pub evidence_references: Vec<String>,
    pub retryable: bool,
    pub recorded_at_unix_ms: u64,
    #[serde(default)]
    pub superseded_by: Option<FailureEntryId>,
}

impl FailureEntry {
    pub fn validate(&self) -> Result<(), String> {
        validate_identifier("Failure entry id", self.id.as_str())?;
        validate_identifier("Failure goal id", &self.goal_id)?;
        if let Some(step_id) = self.step_id.as_deref() {
            validate_identifier("Failure step id", step_id)?;
        }
        if let Some(tool_id) = self.tool_id.as_deref() {
            validate_identifier("Failure tool id", tool_id)?;
        }
        validate_identifier("Failure code", &self.code)?;
        validate_nonempty_bounded("Failure message", &self.message, 2_000)?;
        validate_nonempty_bounded(
            "Failed approach fingerprint",
            &self.failed_approach_fingerprint,
            4_000,
        )?;
        if let Some(root_cause) = self.root_cause.as_deref() {
            validate_nonempty_bounded("Failure root cause", root_cause, 2_000)?;
        }
        if let Some(strategy_change) = self.strategy_change.as_deref() {
            validate_nonempty_bounded("Failure strategy change", strategy_change, 2_000)?;
        }
        let mut evidence = BTreeSet::new();
        for reference in &self.evidence_references {
            validate_nonempty_bounded("Failure evidence reference", reference, 2_000)?;
            if !evidence.insert(reference) {
                return Err(format!(
                    "Duplicate failure evidence reference '{reference}'"
                ));
            }
        }
        if self.strategy_change.is_some() && !self.retryable {
            return Err("A non-retryable failure cannot claim a next strategy change".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct FailureJournal {
    revision: u64,
    updated_at_unix_ms: u64,
    entries: Vec<FailureEntry>,
}

impl FailureJournal {
    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn updated_at_unix_ms(&self) -> u64 {
        self.updated_at_unix_ms
    }

    pub fn entries(&self) -> &[FailureEntry] {
        &self.entries
    }

    pub fn entries_for_goal<'a>(
        &'a self,
        goal_id: &'a str,
    ) -> impl Iterator<Item = &'a FailureEntry> + 'a {
        self.entries
            .iter()
            .filter(move |entry| entry.goal_id == goal_id)
    }

    pub fn record(&mut self, entry: FailureEntry) -> Result<(), String> {
        entry.validate()?;
        if self.entries.iter().any(|existing| existing.id == entry.id) {
            return Err(format!("Failure entry '{}' already exists", entry.id));
        }
        if self.entries.iter().any(|existing| {
            existing.goal_id == entry.goal_id
                && existing.failed_approach_fingerprint == entry.failed_approach_fingerprint
                && existing.code == entry.code
                && existing.superseded_by.is_none()
        }) {
            return Err("The same active failed approach is already journaled".into());
        }
        self.updated_at_unix_ms = self.updated_at_unix_ms.max(entry.recorded_at_unix_ms);
        self.revision = self.revision.saturating_add(1);
        self.entries.push(entry);
        Ok(())
    }

    pub fn supersede(
        &mut self,
        previous_id: &FailureEntryId,
        replacement_id: FailureEntryId,
        now_unix_ms: u64,
    ) -> Result<(), String> {
        if !self.entries.iter().any(|entry| entry.id == replacement_id) {
            return Err(format!(
                "Replacement failure entry '{replacement_id}' is unknown"
            ));
        }
        let previous = self
            .entries
            .iter_mut()
            .find(|entry| &entry.id == previous_id)
            .ok_or_else(|| format!("Failure entry '{previous_id}' is unknown"))?;
        if previous.superseded_by.is_some() {
            return Err(format!(
                "Failure entry '{previous_id}' is already superseded"
            ));
        }
        previous.superseded_by = Some(replacement_id);
        self.updated_at_unix_ms = self.updated_at_unix_ms.max(now_unix_ms);
        self.revision = self.revision.saturating_add(1);
        Ok(())
    }

    pub fn validate(&self) -> Result<(), String> {
        let ids: BTreeSet<_> = self.entries.iter().map(|entry| &entry.id).collect();
        if ids.len() != self.entries.len() {
            return Err("Failure journal contains duplicate entry ids".into());
        }
        for entry in &self.entries {
            entry.validate()?;
            if let Some(replacement) = entry.superseded_by.as_ref()
                && !ids.contains(replacement)
            {
                return Err(format!(
                    "Failure entry '{}' references unknown replacement '{}'",
                    entry.id, replacement
                ));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: &str, fingerprint: &str, at: u64) -> FailureEntry {
        FailureEntry {
            id: FailureEntryId::new(id).unwrap(),
            goal_id: "goal-1".into(),
            step_id: Some("step-1".into()),
            project_id: None,
            capability_id: Some(CapabilityId::new("project.implement").unwrap()),
            tool_id: Some("machine.write_file".into()),
            category: FailureCategory::Verification,
            code: "postcondition_failed".into(),
            message: "The expected file digest was not observed".into(),
            failed_approach_fingerprint: fingerprint.into(),
            root_cause: Some("The tool wrote a different target".into()),
            strategy_change: Some(
                "Resolve the target again and use the verified absolute path".into(),
            ),
            evidence_references: vec!["log:write-1".into()],
            retryable: true,
            recorded_at_unix_ms: at,
            superseded_by: None,
        }
    }

    #[test]
    fn journal_refuses_identical_active_failed_approach() {
        let mut journal = FailureJournal::default();
        journal.record(entry("failure-1", "approach-a", 1)).unwrap();
        assert!(
            journal
                .record(entry("failure-2", "approach-a", 2))
                .unwrap_err()
                .contains("already journaled")
        );
    }

    #[test]
    fn journal_preserves_lineage_when_strategy_changes() {
        let mut journal = FailureJournal::default();
        journal.record(entry("failure-1", "approach-a", 1)).unwrap();
        journal.record(entry("failure-2", "approach-b", 2)).unwrap();
        journal
            .supersede(
                &FailureEntryId::new("failure-1").unwrap(),
                FailureEntryId::new("failure-2").unwrap(),
                3,
            )
            .unwrap();
        assert_eq!(
            journal.entries()[0]
                .superseded_by
                .as_ref()
                .unwrap()
                .as_str(),
            "failure-2"
        );
        assert_eq!(journal.validate(), Ok(()));
    }
}
