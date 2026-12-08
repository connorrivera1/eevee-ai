use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RankForgeStage {
    TopicDiscovery,
    CandidateScoring,
    ConceptSelection,
    Script,
    Assets,
    Voice,
    VideoAssembly,
    Captions,
    QualityControl,
    Scheduling,
    Publishing,
    Analytics,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RankForgeJobStatus {
    Queued,
    Running,
    Paused,
    Failed,
    AwaitingManualUpload,
    Scheduled,
    PartiallyDelivered,
    VerifiedDelivered,
    Cancelled,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PublishingPlatform {
    YouTube,
    TikTok,
    Instagram,
    Other,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DeliveryState {
    NotAttempted,
    Accepted,
    Scheduled,
    AwaitingManualUpload,
    Failed,
    VerifiedPublic,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PlatformDelivery {
    pub platform: PublishingPlatform,
    pub state: DeliveryState,
    pub operation_id: Option<String>,
    pub provider_receipt: Option<String>,
    pub public_url: Option<String>,
    pub verified_at_unix_ms: Option<u64>,
    pub failure: Option<String>,
}

impl PlatformDelivery {
    pub fn validate(&self) -> Result<(), String> {
        if self.state == DeliveryState::VerifiedPublic
            && (self.public_url.as_deref().is_none_or(str::is_empty)
                || self.provider_receipt.as_deref().is_none_or(str::is_empty)
                || self.verified_at_unix_ms.is_none())
        {
            return Err(
                "Verified delivery requires a public URL, receipt, and verification time".into(),
            );
        }
        if matches!(
            self.state,
            DeliveryState::Accepted | DeliveryState::Scheduled
        ) && self.provider_receipt.is_none()
        {
            return Err("Accepted or scheduled delivery requires a provider receipt".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RankForgeFailure {
    pub id: String,
    pub stage: RankForgeStage,
    pub code: String,
    pub detail: String,
    pub attempt: u16,
    pub recovery_skill_id: Option<String>,
    pub verification_id: Option<String>,
    pub resolved: bool,
    pub occurred_at_unix_ms: u64,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RankForgeAnalytics {
    pub views: Option<u64>,
    pub hook_hold_milli: Option<u16>,
    pub retention_milli: Option<u16>,
    pub completion_milli: Option<u16>,
    pub engagement_milli: Option<u16>,
    pub traffic_source_summary: Option<String>,
    pub observed_at_unix_ms: Option<u64>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RankForgeJob {
    pub id: String,
    pub concept: String,
    pub current_stage: RankForgeStage,
    pub status: RankForgeJobStatus,
    #[serde(default)]
    pub artifact_references: BTreeSet<String>,
    #[serde(default)]
    pub failures: Vec<RankForgeFailure>,
    pub retry_count: u16,
    pub scheduled_at_unix_ms: Option<u64>,
    #[serde(default)]
    pub deliveries: BTreeMap<PublishingPlatform, PlatformDelivery>,
    pub analytics: RankForgeAnalytics,
    pub selected_for_analysis: bool,
    pub updated_at_unix_ms: u64,
}

impl RankForgeJob {
    pub fn validate(&self) -> Result<(), String> {
        validate_id(&self.id)?;
        if self.concept.trim().is_empty() {
            return Err("RankForge job concept is required".into());
        }
        for (platform, delivery) in &self.deliveries {
            if platform != &delivery.platform {
                return Err("RankForge delivery key does not match platform".into());
            }
            delivery.validate()?;
        }
        let all_verified = !self.deliveries.is_empty()
            && self
                .deliveries
                .values()
                .all(|delivery| delivery.state == DeliveryState::VerifiedPublic);
        if self.status == RankForgeJobStatus::VerifiedDelivered && !all_verified {
            return Err("RankForge job cannot be delivered while any platform debt remains".into());
        }
        Ok(())
    }

    pub fn record_failure(&mut self, failure: RankForgeFailure) -> Result<(), String> {
        validate_id(&failure.id)?;
        if failure.stage != self.current_stage {
            return Err("RankForge failure must name the current stage".into());
        }
        self.retry_count = self.retry_count.saturating_add(1);
        self.status = RankForgeJobStatus::Failed;
        self.updated_at_unix_ms = self.updated_at_unix_ms.max(failure.occurred_at_unix_ms);
        self.failures.push(failure);
        Ok(())
    }

    pub fn resume_after_recovery(
        &mut self,
        failure_id: &str,
        verification_id: String,
        now_unix_ms: u64,
    ) -> Result<(), String> {
        validate_id(&verification_id)?;
        let failure = self
            .failures
            .iter_mut()
            .find(|failure| failure.id == failure_id)
            .ok_or_else(|| "Unknown RankForge failure".to_string())?;
        failure.verification_id = Some(verification_id);
        failure.resolved = true;
        self.status = RankForgeJobStatus::Running;
        self.updated_at_unix_ms = now_unix_ms;
        Ok(())
    }

    pub fn refresh_delivery_status(&mut self) -> Result<(), String> {
        for delivery in self.deliveries.values() {
            delivery.validate()?;
        }
        self.status = if self.deliveries.is_empty() {
            self.status
        } else if self
            .deliveries
            .values()
            .all(|delivery| delivery.state == DeliveryState::VerifiedPublic)
        {
            RankForgeJobStatus::VerifiedDelivered
        } else if self
            .deliveries
            .values()
            .any(|delivery| delivery.state == DeliveryState::VerifiedPublic)
        {
            RankForgeJobStatus::PartiallyDelivered
        } else if self
            .deliveries
            .values()
            .any(|delivery| delivery.state == DeliveryState::AwaitingManualUpload)
        {
            RankForgeJobStatus::AwaitingManualUpload
        } else if self
            .deliveries
            .values()
            .any(|delivery| delivery.state == DeliveryState::Scheduled)
        {
            RankForgeJobStatus::Scheduled
        } else {
            self.status
        };
        Ok(())
    }
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RankForgeWorkspace {
    #[serde(default)]
    pub jobs: BTreeMap<String, RankForgeJob>,
    pub selected_job_id: Option<String>,
    pub pipeline_health: Option<String>,
    pub updated_at_unix_ms: u64,
}

impl RankForgeWorkspace {
    pub fn validate(&self) -> Result<(), String> {
        for job in self.jobs.values() {
            job.validate()?;
        }
        if self
            .selected_job_id
            .as_ref()
            .is_some_and(|id| !self.jobs.contains_key(id))
        {
            return Err("Selected RankForge job does not exist".into());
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
        return Err("RankForge id must be a 1-180 character identifier".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepted_or_manual_delivery_is_never_called_public() {
        let mut job = RankForgeJob {
            id: "job-1".into(),
            concept: "A clip".into(),
            current_stage: RankForgeStage::Publishing,
            status: RankForgeJobStatus::Running,
            artifact_references: BTreeSet::new(),
            failures: Vec::new(),
            retry_count: 0,
            scheduled_at_unix_ms: None,
            deliveries: BTreeMap::from([
                (
                    PublishingPlatform::YouTube,
                    PlatformDelivery {
                        platform: PublishingPlatform::YouTube,
                        state: DeliveryState::VerifiedPublic,
                        operation_id: Some("upload-y".into()),
                        provider_receipt: Some("youtube:video:1".into()),
                        public_url: Some("https://youtube.example/1".into()),
                        verified_at_unix_ms: Some(2),
                        failure: None,
                    },
                ),
                (
                    PublishingPlatform::TikTok,
                    PlatformDelivery {
                        platform: PublishingPlatform::TikTok,
                        state: DeliveryState::AwaitingManualUpload,
                        operation_id: None,
                        provider_receipt: None,
                        public_url: None,
                        verified_at_unix_ms: None,
                        failure: None,
                    },
                ),
            ]),
            analytics: RankForgeAnalytics::default(),
            selected_for_analysis: false,
            updated_at_unix_ms: 1,
        };
        job.refresh_delivery_status().unwrap();
        assert_eq!(job.status, RankForgeJobStatus::PartiallyDelivered);
        assert_ne!(job.status, RankForgeJobStatus::VerifiedDelivered);
    }

    #[test]
    fn failed_job_resumes_only_with_recovery_verification() {
        let mut job = RankForgeJob {
            id: "job-1".into(),
            concept: "A clip".into(),
            current_stage: RankForgeStage::VideoAssembly,
            status: RankForgeJobStatus::Running,
            artifact_references: BTreeSet::new(),
            failures: Vec::new(),
            retry_count: 0,
            scheduled_at_unix_ms: None,
            deliveries: BTreeMap::new(),
            analytics: RankForgeAnalytics::default(),
            selected_for_analysis: false,
            updated_at_unix_ms: 1,
        };
        job.record_failure(RankForgeFailure {
            id: "failure-1".into(),
            stage: RankForgeStage::VideoAssembly,
            code: "render_failed".into(),
            detail: "encoder exited".into(),
            attempt: 1,
            recovery_skill_id: Some("rankforge.recover_render".into()),
            verification_id: None,
            resolved: false,
            occurred_at_unix_ms: 2,
        })
        .unwrap();
        assert!(
            job.resume_after_recovery("failure-1", "bad id!".into(), 3)
                .is_err()
        );
        job.resume_after_recovery("failure-1", "verify-1".into(), 3)
            .unwrap();
        assert_eq!(job.status, RankForgeJobStatus::Running);
    }
}
