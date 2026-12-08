use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ProjectRecord {
    pub id: String,
    pub name: String,
    pub status: String,
    pub owner_agent: String,
    pub summary: String,
    pub updated_at_unix_ms: u128,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentReportStatus {
    #[default]
    Completed,
    Blocked,
    Failed,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AgentApprovalRequest {
    pub capability: String,
    pub scope: String,
    pub reason: String,
}

/// Provider-neutral facts returned by every Hermes worker. `role_output` must
/// validate against the active agent's role-specific schema before Eevee
/// records completion.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AgentResultPayload {
    pub status: AgentReportStatus,
    pub task: String,
    pub outcome: Option<String>,
    pub issue: Option<String>,
    #[serde(default)]
    pub artifacts: Vec<String>,
    #[serde(default)]
    pub verification_evidence: Vec<String>,
    #[serde(default)]
    pub remaining_risks: Vec<String>,
    #[serde(default)]
    pub approval: Option<AgentApprovalRequest>,
    #[serde(default)]
    pub role_output: serde_json::Value,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct AgentReport {
    pub id: String,
    pub agent_id: String,
    pub status: AgentReportStatus,
    pub task: String,
    pub outcome: Option<String>,
    pub issue: Option<String>,
    pub duration_ms: Option<u64>,
    pub artifacts: Vec<String>,
    pub verification_evidence: Vec<String>,
    pub remaining_risks: Vec<String>,
    pub approval: Option<AgentApprovalRequest>,
    pub role_output: serde_json::Value,
    pub created_at_unix_ms: u128,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AssetRecord {
    pub filename: String,
    pub source: String,
    pub creator: Option<String>,
    pub license: String,
    pub allowed_usage: String,
    pub tags: Vec<String>,
    pub approval_status: String,
    pub local_file_path: String,
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CaptionCue {
    pub start_ms: u32,
    pub end_ms: u32,
    pub text: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct VideoSceneSpec {
    pub start_ms: u32,
    pub end_ms: u32,
    pub narration_text: String,
    pub caption_text: String,
    pub bear_asset: String,
    pub stock_assets: Vec<String>,
    pub background: String,
    pub asset_positions: Vec<String>,
    pub transition: String,
    pub movement: Vec<String>,
    pub audio_cue: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AssetSourceFact {
    pub filename: String,
    pub source: String,
    pub creator: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AssetLicenseFact {
    pub filename: String,
    pub license: String,
    pub allowed_usage: String,
    pub approved: bool,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ValidationResult {
    pub check: String,
    pub passed: bool,
    pub evidence: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct MissingAssetRequest {
    pub description: String,
    pub required_tags: Vec<String>,
    pub reason: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct MissingPoseRequest {
    pub pose: String,
    pub reason: String,
    pub attempted_non_generative_edits: Vec<String>,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RetryInformation {
    pub attempt: u8,
    pub max_attempts: u8,
    pub retryable: bool,
    pub next_action: Option<String>,
}

/// Luna's complete machine-readable result. It deliberately describes a basic
/// asset-compositing workflow and contains no generative-media fields.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct LunaVideoOutput {
    pub job_id: String,
    pub topic: String,
    pub final_script: String,
    #[serde(rename = "estimated_narration_duration")]
    pub estimated_narration_duration_seconds: u16,
    #[serde(rename = "final_video_duration")]
    pub final_video_duration_seconds: Option<u16>,
    pub aspect_ratio: String,
    pub resolution: String,
    pub scene_plan: Vec<VideoSceneSpec>,
    pub caption_timing: Vec<CaptionCue>,
    pub narration_path: Option<String>,
    pub selected_bear_assets: Vec<AssetRecord>,
    pub selected_stock_assets: Vec<AssetRecord>,
    pub asset_sources: Vec<AssetSourceFact>,
    pub asset_licenses: Vec<AssetLicenseFact>,
    pub timeline_specification: Vec<VideoSceneSpec>,
    pub permitted_motion_operations: Vec<String>,
    pub rendered_video_path: Option<String>,
    pub validation_results: Vec<ValidationResult>,
    pub missing_assets: Vec<MissingAssetRequest>,
    pub missing_poses: Vec<MissingPoseRequest>,
    pub risks: Vec<String>,
    pub approval_required: bool,
    pub verification_state: String,
    pub failure_reason: Option<String>,
    pub retry_information: RetryInformation,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn luna_schema_rejects_unknown_fields() {
        let value = serde_json::json!({
            "job_id": "job-1",
            "topic": "stars",
            "final_script": "Stars shine because fusion releases energy.",
            "estimated_narration_duration": 20,
            "final_video_duration": null,
            "aspect_ratio": "9:16",
            "resolution": "1080x1920",
            "scene_plan": [],
            "caption_timing": [],
            "narration_path": null,
            "selected_bear_assets": [],
            "selected_stock_assets": [],
            "asset_sources": [],
            "asset_licenses": [],
            "timeline_specification": [],
            "permitted_motion_operations": ["hard_cut"],
            "rendered_video_path": null,
            "validation_results": [],
            "missing_assets": [],
            "missing_poses": [],
            "risks": [],
            "approval_required": false,
            "verification_state": "blocked_missing_assets",
            "failure_reason": null,
            "retry_information": {"attempt": 0, "max_attempts": 1, "retryable": true, "next_action": "supply approved assets"},
            "generative_video_prompt": "forbidden"
        });
        assert!(serde_json::from_value::<LunaVideoOutput>(value).is_err());
    }
}
