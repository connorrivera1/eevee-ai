use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CampaignStatus {
    Draft,
    Researching,
    Producing,
    AwaitingReview,
    Approved,
    Scheduled,
    Running,
    Completed,
    Cancelled,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ArtifactReviewState {
    Generated,
    QualityChecked,
    Approved,
    Rejected,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct MarketingArtifact {
    pub id: String,
    pub media_kind: String,
    pub provider: String,
    pub source_prompt_digest: String,
    pub artifact_digest: String,
    pub local_reference: String,
    #[serde(default)]
    pub content_summary: String,
    pub cost_micros: u64,
    pub review_state: ArtifactReviewState,
    pub reviewer_reference: Option<String>,
    pub created_at_unix_ms: u64,
}

pub struct MarketingArtifactDraft<'a> {
    pub id: String,
    pub media_kind: String,
    pub provider: String,
    pub source_prompt: &'a str,
    pub artifact_bytes: &'a [u8],
    pub local_reference: String,
    pub cost_micros: u64,
    pub created_at_unix_ms: u64,
}

impl MarketingArtifact {
    pub fn new(draft: MarketingArtifactDraft<'_>) -> Result<Self, String> {
        validate_id(&draft.id)?;
        if draft.source_prompt.trim().is_empty() || draft.artifact_bytes.is_empty() {
            return Err("Marketing artifact requires a prompt and content".into());
        }
        Ok(Self {
            id: draft.id,
            media_kind: draft.media_kind,
            provider: draft.provider,
            source_prompt_digest: digest(draft.source_prompt.as_bytes()),
            artifact_digest: digest(draft.artifact_bytes),
            local_reference: draft.local_reference,
            content_summary: draft.source_prompt.chars().take(2_000).collect(),
            cost_micros: draft.cost_micros,
            review_state: ArtifactReviewState::Generated,
            reviewer_reference: None,
            created_at_unix_ms: draft.created_at_unix_ms,
        })
    }

    pub fn approve(&mut self, reviewer_reference: String) -> Result<(), String> {
        if self.review_state != ArtifactReviewState::QualityChecked {
            return Err("Marketing artifact must pass quality review before approval".into());
        }
        if reviewer_reference.trim().is_empty() {
            return Err("Artifact approval requires a reviewer".into());
        }
        self.review_state = ArtifactReviewState::Approved;
        self.reviewer_reference = Some(reviewer_reference);
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct MarketingExperiment {
    pub id: String,
    pub campaign_id: String,
    pub creative_ids: BTreeSet<String>,
    pub angle: String,
    pub audience: String,
    pub platform: String,
    pub spend_micros: Option<u64>,
    pub impressions: Option<u64>,
    pub ctr_milli: Option<u16>,
    pub conversion_milli: Option<u16>,
    pub roas_milli: Option<u32>,
    pub retention_milli: Option<u16>,
    pub qualitative_notes: Vec<String>,
    pub observation_receipt: Option<String>,
    pub causal_claim_allowed: bool,
}

impl MarketingExperiment {
    pub fn validate(&self) -> Result<(), String> {
        validate_id(&self.id)?;
        if self.causal_claim_allowed
            && (self.impressions.unwrap_or(0) < 1_000 || self.observation_receipt.is_none())
        {
            return Err(
                "Causal marketing claims require sufficient observations and a receipt".into(),
            );
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct MarketingCampaign {
    pub id: String,
    pub objective: String,
    pub product_reference: String,
    pub audience: String,
    pub status: CampaignStatus,
    #[serde(default)]
    pub creative_angles: Vec<String>,
    #[serde(default)]
    pub artifact_ids: BTreeSet<String>,
    pub spend_cap_micros: Option<u64>,
    pub spend_authorization_id: Option<String>,
    pub publish_authorization_id: Option<String>,
    pub publish_operation_id: Option<String>,
    pub provider_receipt: Option<String>,
    pub updated_at_unix_ms: u64,
}

impl MarketingCampaign {
    pub fn schedule(
        &mut self,
        artifacts: &BTreeMap<String, MarketingArtifact>,
        publish_authorization_id: String,
        operation_id: String,
        now_unix_ms: u64,
    ) -> Result<(), String> {
        validate_id(&publish_authorization_id)?;
        validate_id(&operation_id)?;
        if self.artifact_ids.is_empty()
            || self.artifact_ids.iter().any(|id| {
                artifacts
                    .get(id)
                    .is_none_or(|artifact| artifact.review_state != ArtifactReviewState::Approved)
            })
        {
            return Err("Every campaign artifact must be approved before scheduling".into());
        }
        self.publish_authorization_id = Some(publish_authorization_id);
        self.publish_operation_id = Some(operation_id);
        self.status = CampaignStatus::Scheduled;
        self.updated_at_unix_ms = now_unix_ms;
        Ok(())
    }

    pub fn authorize_spend(
        &mut self,
        authorization_id: String,
        cap_micros: u64,
    ) -> Result<(), String> {
        validate_id(&authorization_id)?;
        if cap_micros == 0 {
            return Err("Spend cap must be positive".into());
        }
        self.spend_authorization_id = Some(authorization_id);
        self.spend_cap_micros = Some(cap_micros);
        Ok(())
    }
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct MarketingWorkspace {
    #[serde(default)]
    pub campaigns: BTreeMap<String, MarketingCampaign>,
    #[serde(default)]
    pub artifacts: BTreeMap<String, MarketingArtifact>,
    #[serde(default)]
    pub experiments: BTreeMap<String, MarketingExperiment>,
    pub selected_campaign_id: Option<String>,
    pub updated_at_unix_ms: u64,
}

impl MarketingWorkspace {
    pub fn validate(&self) -> Result<(), String> {
        for campaign in self.campaigns.values() {
            if campaign
                .artifact_ids
                .iter()
                .any(|id| !self.artifacts.contains_key(id))
            {
                return Err("Marketing campaign references an unknown artifact".into());
            }
        }
        for experiment in self.experiments.values() {
            experiment.validate()?;
            if !self.campaigns.contains_key(&experiment.campaign_id) {
                return Err("Marketing experiment references an unknown campaign".into());
            }
        }
        Ok(())
    }

    /// Create one durable, local-only campaign brief without granting spend or
    /// publication authority. The generated records are deliberately useful
    /// draft specifications rather than provider claims: no network request is
    /// made, every artifact costs zero, and all remain in `generated` review
    /// state until a separate quality and owner-approval workflow advances them.
    pub fn create_local_campaign_draft(
        &mut self,
        objective: &str,
        product_reference: &str,
        audience: &str,
        now_unix_ms: u64,
    ) -> Result<String, String> {
        let objective = bounded_required(objective, "Campaign objective", 1_000)?;
        let product_reference = bounded_required(product_reference, "Product reference", 240)?;
        let audience = bounded_required(audience, "Campaign audience", 240)?;
        let campaign_digest =
            digest(format!("{objective}\n{product_reference}\n{audience}").as_bytes());
        let campaign_id = format!("campaign-{}", &campaign_digest[7..27]);
        if let Some(existing) = self.campaigns.get(&campaign_id) {
            if existing.objective != objective
                || existing.product_reference != product_reference
                || existing.audience != audience
            {
                return Err("Campaign identifier collision".into());
            }
            self.selected_campaign_id = Some(campaign_id.clone());
            self.updated_at_unix_ms = now_unix_ms;
            return Ok(campaign_id);
        }

        let creative_angles = vec![
            format!("Problem clarity for {audience}: show the costly uncertainty the product removes"),
            format!("Outcome proof for {product_reference}: demonstrate the decision the customer can make next"),
            "Evidence transparency: distinguish measured, modeled, unavailable, and confirmed-zero inputs".into(),
            "Workflow speed: contrast repeatable operating visibility with manual spreadsheet reconciliation".into(),
            "Owner control: make approval, spend, publishing, and uncertainty boundaries explicit".into(),
        ];
        let mut artifact_ids = BTreeSet::new();
        let brief_id = format!("{campaign_id}.brief");
        let brief_content = format!(
            "Objective: {objective}\nProduct: {product_reference}\nAudience: {audience}\nPositioning: trustworthy operating clarity with explicit evidence boundaries.\nAsset plan: five concept drafts, each requiring quality review before approval.\nApproval gates: no spend and no publication are authorized.\nMeasurement plan: record platform, spend, impressions, CTR, conversion, ROAS, retention, qualitative notes, and provider receipt; do not claim causality from weak data."
        );
        let brief = MarketingArtifact::new(MarketingArtifactDraft {
            id: brief_id.clone(),
            media_kind: "campaign_brief".into(),
            provider: "local_planner".into(),
            source_prompt: &brief_content,
            artifact_bytes: brief_content.as_bytes(),
            local_reference: format!("domain://marketing/{campaign_id}/brief"),
            cost_micros: 0,
            created_at_unix_ms: now_unix_ms,
        })?;
        artifact_ids.insert(brief_id.clone());
        self.artifacts.insert(brief_id, brief);

        for (index, angle) in creative_angles.iter().enumerate() {
            let artifact_id = format!("{campaign_id}.concept-{}", index + 1);
            let concept = format!(
                "Creative concept {} of 5 for {product_reference}. Audience: {audience}. Angle: {angle}. Required deliverables: hook, short script, visual direction, caption, and call to action. Local draft only; quality review is pending; spend and publication remain unauthorized.",
                index + 1
            );
            let artifact = MarketingArtifact::new(MarketingArtifactDraft {
                id: artifact_id.clone(),
                media_kind: "creative_concept".into(),
                provider: "local_planner".into(),
                source_prompt: &concept,
                artifact_bytes: concept.as_bytes(),
                local_reference: format!("domain://marketing/{campaign_id}/concept-{}", index + 1),
                cost_micros: 0,
                created_at_unix_ms: now_unix_ms,
            })?;
            artifact_ids.insert(artifact_id.clone());
            self.artifacts.insert(artifact_id, artifact);
        }

        self.campaigns.insert(
            campaign_id.clone(),
            MarketingCampaign {
                id: campaign_id.clone(),
                objective,
                product_reference,
                audience,
                status: CampaignStatus::Draft,
                creative_angles,
                artifact_ids,
                spend_cap_micros: None,
                spend_authorization_id: None,
                publish_authorization_id: None,
                publish_operation_id: None,
                provider_receipt: None,
                updated_at_unix_ms: now_unix_ms,
            },
        );
        self.selected_campaign_id = Some(campaign_id.clone());
        self.updated_at_unix_ms = now_unix_ms;
        self.validate()?;
        Ok(campaign_id)
    }
}

fn bounded_required(value: &str, label: &str, max_chars: usize) -> Result<String, String> {
    let value = value.trim();
    if value.is_empty() {
        return Err(format!("{label} is required"));
    }
    if value.chars().count() > max_chars {
        return Err(format!("{label} exceeds {max_chars} characters"));
    }
    Ok(value.to_string())
}

fn digest(bytes: &[u8]) -> String {
    format!("sha256:{:x}", Sha256::digest(bytes))
}

fn validate_id(value: &str) -> Result<(), String> {
    if value.is_empty()
        || value.len() > 180
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_' | b':'))
    {
        return Err("Marketing id must be a 1-180 character identifier".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn campaign_cannot_publish_unreviewed_assets_or_spend_without_a_cap() {
        let artifact = MarketingArtifact::new(MarketingArtifactDraft {
            id: "creative-1".into(),
            media_kind: "image".into(),
            provider: "local".into(),
            source_prompt: "Make a product image",
            artifact_bytes: b"image bytes",
            local_reference: "/tmp/image.png".into(),
            cost_micros: 0,
            created_at_unix_ms: 1,
        })
        .unwrap();
        let artifacts = BTreeMap::from([(artifact.id.clone(), artifact)]);
        let mut campaign = MarketingCampaign {
            id: "campaign-1".into(),
            objective: "Test positioning".into(),
            product_reference: "product-1".into(),
            audience: "merchants".into(),
            status: CampaignStatus::AwaitingReview,
            creative_angles: vec!["profit truth".into()],
            artifact_ids: BTreeSet::from(["creative-1".into()]),
            spend_cap_micros: None,
            spend_authorization_id: None,
            publish_authorization_id: None,
            publish_operation_id: None,
            provider_receipt: None,
            updated_at_unix_ms: 1,
        };
        assert!(
            campaign
                .schedule(&artifacts, "approve-1".into(), "publish-1".into(), 2)
                .is_err()
        );
        assert!(campaign.authorize_spend("approve-spend".into(), 0).is_err());
    }

    #[test]
    fn local_campaign_draft_infers_five_concepts_without_spend_or_publish_authority() {
        let mut workspace = MarketingWorkspace::default();
        let campaign_id = workspace
            .create_local_campaign_draft("Launch MyMeridian", "MyMeridian", "Shopify founders", 10)
            .unwrap();
        let campaign = workspace.campaigns.get(&campaign_id).unwrap();
        assert_eq!(campaign.status, CampaignStatus::Draft);
        assert_eq!(campaign.creative_angles.len(), 5);
        assert_eq!(campaign.artifact_ids.len(), 6);
        assert!(campaign.spend_cap_micros.is_none());
        assert!(campaign.spend_authorization_id.is_none());
        assert!(campaign.publish_authorization_id.is_none());
        assert!(campaign.provider_receipt.is_none());
        assert!(campaign.artifact_ids.iter().all(|id| {
            let artifact = workspace.artifacts.get(id).unwrap();
            artifact.cost_micros == 0
                && artifact.review_state == ArtifactReviewState::Generated
                && artifact.local_reference.starts_with("domain://marketing/")
                && !artifact.content_summary.is_empty()
        }));

        let repeated = workspace
            .create_local_campaign_draft("Launch MyMeridian", "MyMeridian", "Shopify founders", 20)
            .unwrap();
        assert_eq!(repeated, campaign_id);
        assert_eq!(workspace.campaigns.len(), 1);
        assert_eq!(workspace.artifacts.len(), 6);
    }

    #[test]
    fn weak_experiment_data_cannot_claim_causality() {
        let experiment = MarketingExperiment {
            id: "experiment-1".into(),
            campaign_id: "campaign-1".into(),
            creative_ids: BTreeSet::new(),
            angle: "angle".into(),
            audience: "audience".into(),
            platform: "platform".into(),
            spend_micros: Some(10),
            impressions: Some(12),
            ctr_milli: Some(100),
            conversion_milli: None,
            roas_milli: None,
            retention_milli: None,
            qualitative_notes: Vec::new(),
            observation_receipt: Some("receipt".into()),
            causal_claim_allowed: true,
        };
        assert!(experiment.validate().is_err());
    }
}
