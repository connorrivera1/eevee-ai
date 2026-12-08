use crate::goals::EvidenceBasis;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BriefingDisplayMode {
    VoiceOnly,
    #[default]
    Guided,
    Workspace,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct OwnerNavigationSettings {
    pub show_supporting_apps_automatically: bool,
    pub ask_before_opening_apps: bool,
    pub briefing_display_mode: BriefingDisplayMode,
}

impl Default for OwnerNavigationSettings {
    fn default() -> Self {
        Self {
            show_supporting_apps_automatically: true,
            ask_before_opening_apps: false,
            briefing_display_mode: BriefingDisplayMode::Guided,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BriefingItemKind {
    Claim,
    Recommendation,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Ord, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BriefingResourceKind {
    YoutubeVideoAnalytics,
    AnalyticsDashboard,
    ApplicationLog,
    SourceFile,
    CalendarConflict,
    ApprovalQueue,
    Deployment,
    Billing,
    ServiceStatus,
    RankForgeJob,
    Report,
    Chart,
    ProjectView,
    Other,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BriefingLocatorKind {
    NativeDeepLink,
    WebUrl,
    FilePath,
    ApplicationView,
    LogQuery,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BriefingActionEffect {
    ReadOnly,
    Consequential,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct BriefingMateriality {
    pub basis_points: u16,
    pub rationale: String,
}

impl BriefingMateriality {
    pub fn validate(&self) -> Result<(), String> {
        if self.basis_points > 10_000 {
            return Err("Briefing materiality cannot exceed 10,000 basis points".into());
        }
        validate_text("Briefing materiality rationale", &self.rationale, 500)
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct BriefingConsequentialAction {
    pub tool_id: String,
    pub proposed_action: String,
    pub consequence: String,
    pub exact_scope: String,
    pub typed_input: Value,
    pub idempotency_key: String,
}

impl BriefingConsequentialAction {
    pub fn validate(&self) -> Result<(), String> {
        validate_identifier("Consequential tool id", &self.tool_id)?;
        validate_text("Consequential proposed action", &self.proposed_action, 500)?;
        validate_text("Consequential consequence", &self.consequence, 700)?;
        validate_text("Consequential exact scope", &self.exact_scope, 2_048)?;
        validate_identifier("Consequential idempotency key", &self.idempotency_key)?;
        if !self.typed_input.is_object() {
            return Err("Consequential briefing input must be a typed JSON object".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct BriefingSupportingResource {
    pub resource_id: String,
    pub application_id: String,
    pub application_name: String,
    pub resource_kind: BriefingResourceKind,
    pub locator_kind: BriefingLocatorKind,
    pub locator: String,
    pub exact_scope: String,
    pub what_to_notice: String,
    pub materiality: BriefingMateriality,
    pub reuse_existing: bool,
    /// A consequential follow-up is never sent through the read-only presentation tool.
    /// If an item also needs a supporting view, that view must be a separate read-only
    /// briefing item so navigation and mutation remain independently authorized.
    pub effect: BriefingActionEffect,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub consequential_action: Option<BriefingConsequentialAction>,
}

impl BriefingSupportingResource {
    pub fn validate(&self) -> Result<(), String> {
        validate_identifier("Briefing resource id", &self.resource_id)?;
        validate_identifier("Briefing application id", &self.application_id)?;
        validate_text("Briefing application name", &self.application_name, 160)?;
        validate_text("Briefing resource locator", &self.locator, 2_048)?;
        validate_text("Briefing exact scope", &self.exact_scope, 2_048)?;
        validate_text("Briefing notice", &self.what_to_notice, 1_000)?;
        self.materiality.validate()?;
        match (self.effect, &self.consequential_action) {
            (BriefingActionEffect::ReadOnly, None) => Ok(()),
            (BriefingActionEffect::Consequential, Some(action)) => action.validate(),
            (BriefingActionEffect::ReadOnly, Some(_)) => {
                Err("Read-only briefing resources cannot carry a consequential action".into())
            }
            (BriefingActionEffect::Consequential, None) => {
                Err("Consequential briefing resources require an exact typed action".into())
            }
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct BriefingEvidence {
    pub evidence_id: String,
    pub source: String,
    pub summary: String,
    pub captured_at_unix_ms: u64,
    pub basis: EvidenceBasis,
    pub confidence_basis_points: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supporting_resource: Option<BriefingSupportingResource>,
}

impl BriefingEvidence {
    pub fn validate(&self) -> Result<(), String> {
        validate_identifier("Briefing evidence id", &self.evidence_id)?;
        validate_text("Briefing evidence source", &self.source, 500)?;
        validate_text("Briefing evidence summary", &self.summary, 2_000)?;
        if self.confidence_basis_points > 10_000 {
            return Err("Briefing evidence confidence cannot exceed 10,000 basis points".into());
        }
        if let Some(resource) = &self.supporting_resource {
            resource.validate()?;
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct BriefingItem {
    pub item_id: String,
    pub kind: BriefingItemKind,
    pub claim_or_recommendation: String,
    pub strongest_evidence: BriefingEvidence,
}

impl BriefingItem {
    pub fn validate(&self) -> Result<(), String> {
        validate_identifier("Briefing item id", &self.item_id)?;
        validate_text(
            "Briefing claim or recommendation",
            &self.claim_or_recommendation,
            2_000,
        )?;
        self.strongest_evidence.validate()
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Briefing {
    pub briefing_id: String,
    pub title: String,
    pub created_at_unix_ms: u64,
    pub items: Vec<BriefingItem>,
}

impl Briefing {
    pub fn validate(&self) -> Result<(), String> {
        validate_identifier("Briefing id", &self.briefing_id)?;
        validate_text("Briefing title", &self.title, 500)?;
        if self.items.is_empty() || self.items.len() > 64 {
            return Err("Briefings require 1-64 items".into());
        }
        let mut item_ids = BTreeSet::new();
        let mut evidence_ids = BTreeSet::new();
        for item in &self.items {
            item.validate()?;
            if !item_ids.insert(&item.item_id) {
                return Err(format!("Duplicate briefing item '{}'", item.item_id));
            }
            if !evidence_ids.insert(&item.strongest_evidence.evidence_id) {
                return Err(format!(
                    "Duplicate briefing evidence '{}'",
                    item.strongest_evidence.evidence_id
                ));
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct BriefingPresentationRequest {
    pub briefing_id: String,
    pub item_id: String,
    pub evidence_id: String,
    pub resource_id: String,
    pub application_id: String,
    pub application_name: String,
    pub resource_kind: BriefingResourceKind,
    pub locator_kind: BriefingLocatorKind,
    pub locator: String,
    pub exact_scope: String,
    pub what_to_notice: String,
    pub reuse_existing: bool,
    pub read_only: bool,
}

impl BriefingPresentationRequest {
    pub fn validate(&self) -> Result<(), String> {
        for (label, value) in [
            ("Briefing id", self.briefing_id.as_str()),
            ("Briefing item id", self.item_id.as_str()),
            ("Briefing evidence id", self.evidence_id.as_str()),
            ("Briefing resource id", self.resource_id.as_str()),
            ("Briefing application id", self.application_id.as_str()),
        ] {
            validate_identifier(label, value)?;
        }
        validate_text("Briefing application name", &self.application_name, 160)?;
        validate_text("Briefing locator", &self.locator, 2_048)?;
        validate_text("Briefing exact scope", &self.exact_scope, 2_048)?;
        validate_text("Briefing notice", &self.what_to_notice, 1_000)?;
        if !self.read_only {
            return Err("The briefing presentation tool accepts read-only navigation only".into());
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BriefingNavigationStatus {
    Visible,
    Failed,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct BriefingNavigationReceipt {
    pub briefing_id: String,
    pub item_id: String,
    pub evidence_id: String,
    pub resource_id: String,
    pub application_id: String,
    pub locator: String,
    pub what_to_notice: String,
    pub status: BriefingNavigationStatus,
    pub window_reused: bool,
    pub visibility_verified: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visible_state_reference: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure_code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure_message: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval_id: Option<String>,
    pub completed_at_unix_ms: u64,
}

impl BriefingNavigationReceipt {
    pub fn validate(&self) -> Result<(), String> {
        for (label, value) in [
            ("Briefing id", self.briefing_id.as_str()),
            ("Briefing item id", self.item_id.as_str()),
            ("Briefing evidence id", self.evidence_id.as_str()),
            ("Briefing resource id", self.resource_id.as_str()),
            ("Briefing application id", self.application_id.as_str()),
        ] {
            validate_identifier(label, value)?;
        }
        validate_text("Briefing receipt locator", &self.locator, 2_048)?;
        validate_text("Briefing receipt notice", &self.what_to_notice, 1_000)?;
        if let Some(approval_id) = &self.approval_id {
            validate_identifier("Briefing approval id", approval_id)?;
        }
        match self.status {
            BriefingNavigationStatus::Visible => {
                if !self.visibility_verified {
                    return Err(
                        "Visible briefing navigation requires verified application state".into(),
                    );
                }
                validate_text(
                    "Visible briefing state reference",
                    self.visible_state_reference.as_deref().unwrap_or_default(),
                    2_048,
                )?;
                if self.failure_code.is_some() || self.failure_message.is_some() {
                    return Err("Visible briefing navigation cannot contain a failure".into());
                }
            }
            BriefingNavigationStatus::Failed => {
                if self.visibility_verified || self.visible_state_reference.is_some() {
                    return Err("Failed briefing navigation cannot claim visible state".into());
                }
                validate_text(
                    "Briefing navigation failure code",
                    self.failure_code.as_deref().unwrap_or_default(),
                    160,
                )?;
                validate_text(
                    "Briefing navigation failure message",
                    self.failure_message.as_deref().unwrap_or_default(),
                    1_000,
                )?;
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct BriefingOpenedResourceEvidence {
    pub opened_evidence_id: String,
    pub briefing_id: String,
    pub item_id: String,
    pub source_evidence_id: String,
    pub resource_id: String,
    pub application_id: String,
    pub locator: String,
    pub what_to_notice: String,
    pub visible_state_reference: String,
    pub window_reused: bool,
    pub recorded_at_unix_ms: u64,
}

impl BriefingOpenedResourceEvidence {
    pub fn validate(&self) -> Result<(), String> {
        for (label, value) in [
            ("Opened evidence id", self.opened_evidence_id.as_str()),
            ("Briefing id", self.briefing_id.as_str()),
            ("Briefing item id", self.item_id.as_str()),
            ("Source evidence id", self.source_evidence_id.as_str()),
            ("Briefing resource id", self.resource_id.as_str()),
            ("Briefing application id", self.application_id.as_str()),
        ] {
            validate_identifier(label, value)?;
        }
        validate_text("Opened resource locator", &self.locator, 2_048)?;
        validate_text("Opened resource notice", &self.what_to_notice, 1_000)?;
        validate_text(
            "Opened resource visible state reference",
            &self.visible_state_reference,
            2_048,
        )
    }
}

fn validate_identifier(label: &str, value: &str) -> Result<(), String> {
    if value.is_empty()
        || value.len() > 160
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b':'))
    {
        return Err(format!("{label} must be 1-160 ASCII identifier characters"));
    }
    Ok(())
}

fn validate_text(label: &str, value: &str, max: usize) -> Result<(), String> {
    let value = value.trim();
    if value.is_empty() || value.chars().count() > max || value.chars().any(char::is_control) {
        return Err(format!(
            "{label} must be non-empty, bounded text without control characters"
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn navigation_settings_default_to_guided_automatic_read_only_support() {
        let settings = OwnerNavigationSettings::default();
        assert!(settings.show_supporting_apps_automatically);
        assert!(!settings.ask_before_opening_apps);
        assert_eq!(settings.briefing_display_mode, BriefingDisplayMode::Guided);
        assert_eq!(
            serde_json::to_value(settings).unwrap(),
            serde_json::json!({
                "show_supporting_apps_automatically": true,
                "ask_before_opening_apps": false,
                "briefing_display_mode": "guided"
            })
        );
    }

    #[test]
    fn receipt_cannot_claim_visibility_without_direct_verification() {
        let receipt = BriefingNavigationReceipt {
            briefing_id: "briefing-1".into(),
            item_id: "item-1".into(),
            evidence_id: "evidence-1".into(),
            resource_id: "resource-1".into(),
            application_id: "com.apple.Console".into(),
            locator: "log://build".into(),
            what_to_notice: "Notice the exact build failure".into(),
            status: BriefingNavigationStatus::Visible,
            window_reused: true,
            visibility_verified: false,
            visible_state_reference: None,
            failure_code: None,
            failure_message: None,
            approval_id: None,
            completed_at_unix_ms: 1,
        };
        assert!(receipt.validate().is_err());
    }

    #[test]
    fn consequential_resource_requires_an_exact_typed_action() {
        let resource = BriefingSupportingResource {
            resource_id: "resource-1".into(),
            application_id: "com.example.app".into(),
            application_name: "Example".into(),
            resource_kind: BriefingResourceKind::ProjectView,
            locator_kind: BriefingLocatorKind::ApplicationView,
            locator: "project/1".into(),
            exact_scope: "project:1".into(),
            what_to_notice: "The pending production change".into(),
            materiality: BriefingMateriality {
                basis_points: 9_000,
                rationale: "Directly affects production".into(),
            },
            reuse_existing: true,
            effect: BriefingActionEffect::Consequential,
            consequential_action: None,
        };
        assert!(resource.validate().is_err());
    }
}
