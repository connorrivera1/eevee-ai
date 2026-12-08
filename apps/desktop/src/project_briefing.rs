use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use chrono::{DateTime, Duration as ChronoDuration, SecondsFormat, Utc};
use eevee_actions::{
    Briefing, BriefingActionEffect, BriefingEvidence, BriefingItem, BriefingItemKind,
    BriefingLocatorKind, BriefingMateriality, BriefingResourceKind, BriefingSupportingResource,
    EvidenceBasis, EvidenceVerdict,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Manager, State};

use super::RuntimeState;

const EEVEE_REPOSITORY_ROOT: &str = "/Users/connorrivera/Developer/Eevee";
const EEVEE_REPOSITORY_ROOT_ID: &str = "eevee_repository_root";
pub(crate) const PROJECT_HEALTH_RESOURCE_ID: &str = "eevee_project_health_report";
const PROJECT_HEALTH_RELATIVE_PATH: &str = "artifacts/project-health/latest.json";
const PROJECT_HEALTH_SCHEMA_VERSION: u16 = 1;
const PROJECT_HEALTH_MAX_BYTES: u64 = 128 * 1024;
const PROJECT_HEALTH_MAX_AGE_HOURS: i64 = 24;
const PROJECT_HEALTH_FUTURE_TOLERANCE_MINUTES: i64 = 5;
const PROJECT_HEALTH_MAX_SUMMARY_CHARS: usize = 240;
const MAX_SOURCE_SCAN_ENTRIES: usize = 100_000;
const STAGE_IDS: [ProjectHealthStageId; 8] = [
    ProjectHealthStageId::UiTypecheck,
    ProjectHealthStageId::UiLint,
    ProjectHealthStageId::UiTests,
    ProjectHealthStageId::RustTests,
    ProjectHealthStageId::BundleBuild,
    ProjectHealthStageId::CodeSignature,
    ProjectHealthStageId::Install,
    ProjectHealthStageId::Launch,
];

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ProjectBriefingOverallStatus {
    VerifiedHealthy,
    VerifiedUnhealthy,
    Unverified,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum FactVerification {
    Confirmed,
    Unverified,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum FactHealth {
    Healthy,
    Unhealthy,
    Unknown,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ProjectFactId {
    Repository,
    Runtime,
    Build,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ProjectBriefingEvidenceKind {
    RepositoryRoot,
    RuntimeSnapshot,
    ProjectHealthReport,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ProjectHealthStatus {
    Running,
    Passed,
    Failed,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ProjectHealthStageStatus {
    Pending,
    Running,
    Passed,
    Failed,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ProjectHealthStageId {
    UiTypecheck,
    UiLint,
    UiTests,
    RustTests,
    BundleBuild,
    CodeSignature,
    Install,
    Launch,
}

impl ProjectHealthStageId {
    fn label(self) -> &'static str {
        match self {
            Self::UiTypecheck => "ui_typecheck",
            Self::UiLint => "ui_lint",
            Self::UiTests => "ui_tests",
            Self::RustTests => "rust_tests",
            Self::BundleBuild => "bundle_build",
            Self::CodeSignature => "code_signature",
            Self::Install => "install",
            Self::Launch => "launch",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub(crate) struct ProjectRepositorySummary {
    root_id: String,
    available: bool,
    canonical_root_verified: bool,
    verification: FactVerification,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub(crate) struct ProjectRuntimeSummary {
    runtime_status: String,
    kernel_status: String,
    application_state: String,
    snapshot_revision: u64,
    verification: FactVerification,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub(crate) struct ProjectHealthStageSummary {
    stage: ProjectHealthStageId,
    status: ProjectHealthStageStatus,
    started_at: Option<String>,
    updated_at: Option<String>,
    completed_at: Option<String>,
    summary: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub(crate) struct ProjectBuildReportSummary {
    resource_id: String,
    source_status: Option<ProjectHealthStatus>,
    verification: FactVerification,
    fresh: bool,
    age_seconds: Option<i64>,
    unverified_reason: Option<String>,
    started_at: Option<String>,
    updated_at: Option<String>,
    completed_at: Option<String>,
    failed_stage: Option<ProjectHealthStageId>,
    stages: Vec<ProjectHealthStageSummary>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub(crate) struct ProjectBriefingFact {
    fact_id: ProjectFactId,
    label: String,
    summary: String,
    verification: FactVerification,
    health: FactHealth,
    evidence_ids: Vec<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub(crate) struct ProjectBriefingEvidence {
    evidence_id: String,
    kind: ProjectBriefingEvidenceKind,
    source: String,
    sha256: Option<String>,
    observed_at: String,
    fresh: bool,
    verification: FactVerification,
    detail: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub(crate) struct ProjectSupportingResource {
    resource_id: String,
    display_name: String,
    application: String,
    available: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub(crate) struct EeveeProjectStatusBriefing {
    schema_version: String,
    project_id: String,
    project_name: String,
    observed_at: String,
    overall_status: ProjectBriefingOverallStatus,
    repository: ProjectRepositorySummary,
    runtime: ProjectRuntimeSummary,
    build_report: ProjectBuildReportSummary,
    facts: Vec<ProjectBriefingFact>,
    evidence: Vec<ProjectBriefingEvidence>,
    supporting_resource: ProjectSupportingResource,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ProjectHealthResourceRevealStatus {
    OpenedVerified,
    OpenedUnverified,
    AwaitingApproval,
    Failed,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub(crate) struct ProjectHealthResourceRevealReceipt {
    schema_version: String,
    resource_id: String,
    status: ProjectHealthResourceRevealStatus,
    application: String,
    finder_request_accepted: bool,
    exact_selection_verified: bool,
    resource_sha256: Option<String>,
    detail: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum EeveeWindowFocusStatus {
    Focused,
    FocusUnverified,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub(crate) struct EeveeWindowFocusReceipt {
    schema_version: String,
    window_label: String,
    status: EeveeWindowFocusStatus,
    visible: bool,
    minimized: bool,
    focused: bool,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ProjectHealthReportFile {
    schema_version: u16,
    status: ProjectHealthStatus,
    started_at: String,
    updated_at: String,
    completed_at: Option<String>,
    failed_stage: Option<ProjectHealthStageId>,
    stages: ProjectHealthStagesFile,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ProjectHealthStagesFile {
    ui_typecheck: ProjectHealthStageFile,
    ui_lint: ProjectHealthStageFile,
    ui_tests: ProjectHealthStageFile,
    rust_tests: ProjectHealthStageFile,
    bundle_build: ProjectHealthStageFile,
    code_signature: ProjectHealthStageFile,
    install: ProjectHealthStageFile,
    launch: ProjectHealthStageFile,
}

impl ProjectHealthStagesFile {
    fn ordered(&self) -> [(ProjectHealthStageId, &ProjectHealthStageFile); 8] {
        [
            (ProjectHealthStageId::UiTypecheck, &self.ui_typecheck),
            (ProjectHealthStageId::UiLint, &self.ui_lint),
            (ProjectHealthStageId::UiTests, &self.ui_tests),
            (ProjectHealthStageId::RustTests, &self.rust_tests),
            (ProjectHealthStageId::BundleBuild, &self.bundle_build),
            (ProjectHealthStageId::CodeSignature, &self.code_signature),
            (ProjectHealthStageId::Install, &self.install),
            (ProjectHealthStageId::Launch, &self.launch),
        ]
    }

    fn get(&self, id: ProjectHealthStageId) -> &ProjectHealthStageFile {
        match id {
            ProjectHealthStageId::UiTypecheck => &self.ui_typecheck,
            ProjectHealthStageId::UiLint => &self.ui_lint,
            ProjectHealthStageId::UiTests => &self.ui_tests,
            ProjectHealthStageId::RustTests => &self.rust_tests,
            ProjectHealthStageId::BundleBuild => &self.bundle_build,
            ProjectHealthStageId::CodeSignature => &self.code_signature,
            ProjectHealthStageId::Install => &self.install,
            ProjectHealthStageId::Launch => &self.launch,
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ProjectHealthStageFile {
    status: ProjectHealthStageStatus,
    started_at: Option<String>,
    updated_at: Option<String>,
    completed_at: Option<String>,
    summary: Option<String>,
}

#[derive(Clone, Debug)]
struct RepositoryObservation {
    summary: ProjectRepositorySummary,
    evidence: Option<ProjectBriefingEvidence>,
}

#[derive(Clone, Debug)]
struct BuildObservation {
    summary: ProjectBuildReportSummary,
    evidence: Option<ProjectBriefingEvidence>,
    resource_available: bool,
}

#[derive(Clone, Debug)]
enum FinderRevealObservation {
    OpenedVerified(String),
    // Retained as an explicit fail-closed receipt state for hosts that accept
    // the reveal request but cannot prove the exact selection. The current
    // macOS host either verifies the selection or reports failure.
    #[allow(dead_code)]
    OpenedUnverified(String),
    AwaitingApproval(String),
    Failed(String),
}

#[tauri::command]
pub(crate) async fn get_eevee_project_status_briefing(
    state: State<'_, RuntimeState>,
) -> Result<EeveeProjectStatusBriefing, String> {
    // Clone the small runtime projection under the mutex, then release it
    // before any repository canonicalization, report I/O, or source scanning.
    let snapshot = {
        let runtime = state
            .runtime
            .lock()
            .map_err(|_| "Runtime state lock was poisoned".to_string())?;
        runtime.snapshot()
    };
    let application_state = serde_json::to_value(snapshot.application_state.state)
        .ok()
        .and_then(|value| value.as_str().map(str::to_string))
        .unwrap_or_else(|| "unknown".into());
    let runtime = ProjectRuntimeSummary {
        runtime_status: snapshot.runtime_status,
        kernel_status: snapshot.kernel_status,
        application_state,
        snapshot_revision: snapshot.snapshot_revision,
        verification: FactVerification::Confirmed,
    };

    tauri::async_runtime::spawn_blocking(move || {
        project_status_briefing_from_root(
            Path::new(EEVEE_REPOSITORY_ROOT),
            runtime,
            Utc::now(),
            true,
        )
    })
    .await
    .map_err(|_| "Eevee project-status inspection did not complete.".to_string())
}

#[tauri::command]
pub(crate) async fn reveal_project_health_resource(
    app: AppHandle,
    state: State<'_, RuntimeState>,
    resource_id: String,
) -> Result<ProjectHealthResourceRevealReceipt, String> {
    if resource_id != PROJECT_HEALTH_RESOURCE_ID {
        return Ok(reveal_receipt(
            "rejected-resource-id",
            FinderRevealObservation::Failed(
                "Only Eevee's fixed project-health report can be revealed.".into(),
            ),
            None,
        ));
    }
    let resource_sha256 = validated_health_report_sha256(Path::new(EEVEE_REPOSITORY_ROOT)).ok();
    let now = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|duration| duration.as_millis().min(u64::MAX as u128) as u64)
        .unwrap_or_default();
    let briefing = project_health_evidence_briefing(now);
    let response = super::present_briefing(app, state, briefing).await?;
    let result =
        response.item_results.into_iter().next().ok_or_else(|| {
            "Eevee did not return a project-health navigation result.".to_string()
        })?;
    let observation = match result.status {
        super::BriefingItemPresentationStatus::OpenedVerified => {
            FinderRevealObservation::OpenedVerified(
                "Finder opened and visibly selected the exact fixed project-health report through the registered briefing tool."
                    .into(),
            )
        }
        super::BriefingItemPresentationStatus::AwaitingApproval => {
            FinderRevealObservation::AwaitingApproval(
                "The exact Finder navigation is waiting for owner approval.".into(),
            )
        }
        super::BriefingItemPresentationStatus::Skipped => FinderRevealObservation::Failed(
            result
                .failure
                .unwrap_or_else(|| "Supporting application navigation was skipped.".into()),
        ),
        super::BriefingItemPresentationStatus::Blocked => FinderRevealObservation::Failed(
            result
                .failure
                .unwrap_or_else(|| "The fixed project-health report could not be shown.".into()),
        ),
    };
    Ok(reveal_receipt(
        PROJECT_HEALTH_RESOURCE_ID,
        observation,
        resource_sha256,
    ))
}

pub(crate) fn project_health_evidence_briefing(now_unix_ms: u64) -> Briefing {
    project_health_evidence_briefing_from_root(Path::new(EEVEE_REPOSITORY_ROOT), now_unix_ms)
}

fn project_health_evidence_briefing_from_root(root: &Path, now_unix_ms: u64) -> Briefing {
    let path = root.join(PROJECT_HEALTH_RELATIVE_PATH);
    let resource_sha256 = validated_health_report_sha256(root).ok();
    Briefing {
        briefing_id: format!("eevee-project-health-{now_unix_ms}"),
        title: "Eevee project health".into(),
        created_at_unix_ms: now_unix_ms,
        items: vec![BriefingItem {
            item_id: "project-health".into(),
            kind: BriefingItemKind::Claim,
            claim_or_recommendation:
                "The fixed project-health report supports the current build-status briefing."
                    .into(),
            strongest_evidence: BriefingEvidence {
                evidence_id: format!("project-health-evidence-{now_unix_ms}"),
                source: PROJECT_HEALTH_RESOURCE_ID.into(),
                summary:
                    "The fixed, bounded project-health report is the strongest supporting artifact."
                        .into(),
                captured_at_unix_ms: now_unix_ms,
                basis: if resource_sha256.is_some() {
                    EvidenceBasis::Direct
                } else {
                    EvidenceBasis::Unverified
                },
                confidence_basis_points: if resource_sha256.is_some() { 10_000 } else { 0 },
                supporting_resource: Some(BriefingSupportingResource {
                    resource_id: PROJECT_HEALTH_RESOURCE_ID.into(),
                    application_id: "com.apple.finder".into(),
                    application_name: "Finder".into(),
                    resource_kind: BriefingResourceKind::Report,
                    locator_kind: BriefingLocatorKind::FilePath,
                    locator: path.to_string_lossy().into_owned(),
                    exact_scope: path.to_string_lossy().into_owned(),
                    what_to_notice:
                        "Finder has selected the exact latest.json acceptance artifact at Eevee's fixed project-health path."
                            .into(),
                    materiality: BriefingMateriality {
                        basis_points: 10_000,
                        rationale:
                            "The report is the direct acceptance artifact for the project-health claim."
                                .into(),
                    },
                    reuse_existing: true,
                    effect: BriefingActionEffect::ReadOnly,
                    consequential_action: None,
                }),
            },
        }],
    }
}

#[tauri::command]
pub(crate) fn focus_eevee_window(app: AppHandle) -> Result<EeveeWindowFocusReceipt, String> {
    let window = app
        .get_webview_window("main")
        .ok_or_else(|| "Eevee's main window is unavailable".to_string())?;
    window.show().map_err(|error| error.to_string())?;
    window.unminimize().map_err(|error| error.to_string())?;
    window.set_focus().map_err(|error| error.to_string())?;
    let visible = window.is_visible().unwrap_or(false);
    let minimized = window.is_minimized().unwrap_or(true);
    let focused = window.is_focused().unwrap_or(false);
    Ok(window_focus_receipt(visible, minimized, focused))
}

fn project_status_briefing_from_root(
    root: &Path,
    runtime: ProjectRuntimeSummary,
    now: DateTime<Utc>,
    enforce_fixed_root: bool,
) -> EeveeProjectStatusBriefing {
    let observed_at = timestamp(now);
    let repository = inspect_repository(root, &observed_at, enforce_fixed_root);
    let build = inspect_build_report(root, now, &observed_at);

    let repository_health =
        if repository.summary.available && repository.summary.canonical_root_verified {
            FactHealth::Healthy
        } else {
            FactHealth::Unknown
        };
    let repository_fact = ProjectBriefingFact {
        fact_id: ProjectFactId::Repository,
        label: "Eevee repository".into(),
        summary: if repository_health == FactHealth::Healthy {
            "The fixed Eevee repository root and required Cargo manifests are available.".into()
        } else {
            "The fixed Eevee repository root could not be verified.".into()
        },
        verification: repository.summary.verification,
        health: repository_health,
        evidence_ids: repository
            .evidence
            .as_ref()
            .map(|evidence| vec![evidence.evidence_id.clone()])
            .unwrap_or_default(),
    };

    let runtime_health = if runtime.runtime_status == "ready" && runtime.kernel_status == "ready" {
        FactHealth::Healthy
    } else {
        FactHealth::Unhealthy
    };
    let runtime_evidence = runtime_evidence(&runtime, &observed_at);
    let runtime_fact = ProjectBriefingFact {
        fact_id: ProjectFactId::Runtime,
        label: "Eevee runtime".into(),
        summary: format!(
            "Runtime is {}; Kernel is {}; application state is {}.",
            runtime.runtime_status, runtime.kernel_status, runtime.application_state
        ),
        verification: FactVerification::Confirmed,
        health: runtime_health,
        evidence_ids: vec![runtime_evidence.evidence_id.clone()],
    };

    let build_health = match (build.summary.verification, build.summary.source_status) {
        (FactVerification::Confirmed, Some(ProjectHealthStatus::Passed)) => FactHealth::Healthy,
        (FactVerification::Confirmed, Some(ProjectHealthStatus::Failed)) => FactHealth::Unhealthy,
        _ => FactHealth::Unknown,
    };
    let build_fact = ProjectBriefingFact {
        fact_id: ProjectFactId::Build,
        label: "Build and launch health".into(),
        summary: build_fact_summary(&build.summary),
        verification: build.summary.verification,
        health: build_health,
        evidence_ids: build
            .evidence
            .as_ref()
            .map(|evidence| vec![evidence.evidence_id.clone()])
            .unwrap_or_default(),
    };

    let facts = vec![repository_fact, runtime_fact, build_fact];
    let overall_status = if facts
        .iter()
        .any(|fact| fact.verification == FactVerification::Unverified)
    {
        ProjectBriefingOverallStatus::Unverified
    } else if facts
        .iter()
        .any(|fact| fact.health == FactHealth::Unhealthy)
    {
        ProjectBriefingOverallStatus::VerifiedUnhealthy
    } else {
        ProjectBriefingOverallStatus::VerifiedHealthy
    };

    let mut evidence = Vec::with_capacity(3);
    if let Some(repository_evidence) = repository.evidence {
        evidence.push(repository_evidence);
    }
    evidence.push(runtime_evidence);
    if let Some(build_evidence) = build.evidence {
        evidence.push(build_evidence);
    }

    EeveeProjectStatusBriefing {
        schema_version: "eevee.project_status_briefing/v1".into(),
        project_id: "eevee".into(),
        project_name: "Eevee.".into(),
        observed_at,
        overall_status,
        repository: repository.summary,
        runtime,
        build_report: build.summary,
        facts,
        evidence,
        supporting_resource: ProjectSupportingResource {
            resource_id: PROJECT_HEALTH_RESOURCE_ID.into(),
            display_name: "Eevee project health report".into(),
            application: "Finder".into(),
            available: build.resource_available,
        },
    }
}

fn inspect_repository(
    root: &Path,
    observed_at: &str,
    enforce_fixed_root: bool,
) -> RepositoryObservation {
    let canonical = fs::canonicalize(root).ok();
    let fixed_root_matches = !enforce_fixed_root
        || canonical
            .as_deref()
            .is_some_and(|path| path == Path::new(EEVEE_REPOSITORY_ROOT));
    let required = [
        root.join("Cargo.toml"),
        root.join("apps/desktop/Cargo.toml"),
    ];
    let available = canonical.as_deref().is_some_and(Path::is_dir)
        && required.iter().all(|path| {
            fs::symlink_metadata(path)
                .ok()
                .is_some_and(|metadata| metadata.is_file() && !metadata.file_type().is_symlink())
        });
    let canonical_root_verified = available && fixed_root_matches;
    let verification = if canonical_root_verified {
        FactVerification::Confirmed
    } else {
        FactVerification::Unverified
    };
    let evidence = if canonical_root_verified {
        let material = canonical
            .as_deref()
            .unwrap_or(root)
            .to_string_lossy()
            .into_owned();
        let digest = format!("{:x}", Sha256::digest(material.as_bytes()));
        ProjectBriefingEvidence {
            evidence_id: format!("repository-root-{}", &digest[..16]),
            kind: ProjectBriefingEvidenceKind::RepositoryRoot,
            source: EEVEE_REPOSITORY_ROOT_ID.into(),
            sha256: Some(digest),
            observed_at: observed_at.into(),
            fresh: true,
            verification: FactVerification::Confirmed,
            detail: "Canonical root and required Cargo manifests were observed directly.".into(),
        }
    } else {
        let detail = if canonical.is_none() {
            "The fixed Eevee repository root was not observed.".to_string()
        } else if !fixed_root_matches {
            "The observed repository root did not match the fixed Eevee root.".to_string()
        } else {
            "The fixed Eevee repository root is missing one or more required manifests.".to_string()
        };
        ProjectBriefingEvidence {
            evidence_id: "repository-root-unverified".into(),
            kind: ProjectBriefingEvidenceKind::RepositoryRoot,
            source: EEVEE_REPOSITORY_ROOT_ID.into(),
            sha256: None,
            observed_at: observed_at.into(),
            fresh: false,
            verification: FactVerification::Unverified,
            detail,
        }
    };
    RepositoryObservation {
        summary: ProjectRepositorySummary {
            root_id: EEVEE_REPOSITORY_ROOT_ID.into(),
            available,
            canonical_root_verified,
            verification,
        },
        evidence: Some(evidence),
    }
}

fn inspect_build_report(root: &Path, now: DateTime<Utc>, observed_at: &str) -> BuildObservation {
    let path = match validated_health_report_path(root) {
        Ok(path) => path,
        Err(reason) => {
            return unverified_build_observation(reason, observed_at, false);
        }
    };
    let bytes = match read_bounded_report(&path) {
        Ok(bytes) => bytes,
        Err(reason) => {
            return unverified_build_observation(reason, observed_at, true);
        }
    };
    let digest = format!("{:x}", Sha256::digest(&bytes));
    let evidence_id = format!("project-health-report-{}", &digest[..16]);
    let mut summary = match serde_json::from_slice::<ProjectHealthReportFile>(&bytes)
        .map_err(|error| format!("Project-health report schema is invalid: {error}"))
        .and_then(|report| validated_build_summary(root, report, now))
    {
        Ok(summary) => summary,
        Err(reason) => unverified_build_summary(reason),
    };
    let detail = summary.unverified_reason.clone().unwrap_or_else(|| {
        "The fixed project-health report passed strict schema and freshness checks.".into()
    });
    let evidence = ProjectBriefingEvidence {
        evidence_id,
        kind: ProjectBriefingEvidenceKind::ProjectHealthReport,
        source: PROJECT_HEALTH_RESOURCE_ID.into(),
        sha256: Some(digest),
        observed_at: observed_at.into(),
        fresh: summary.fresh,
        verification: summary.verification,
        detail,
    };
    if summary.resource_id.is_empty() {
        summary.resource_id = PROJECT_HEALTH_RESOURCE_ID.into();
    }
    BuildObservation {
        summary,
        evidence: Some(evidence),
        resource_available: true,
    }
}

pub(crate) fn current_project_health_recommendation(
    now_unix_ms: u64,
) -> super::recommendations::ProjectHealthRecommendationOutcome {
    project_health_recommendation_from_root(Path::new(EEVEE_REPOSITORY_ROOT), now_unix_ms)
}

fn project_health_recommendation_from_root(
    root: &Path,
    now_unix_ms: u64,
) -> super::recommendations::ProjectHealthRecommendationOutcome {
    use super::recommendations::{
        ProjectHealthInsufficientDataReason, ProjectHealthObservationAdapterInput,
        ProjectHealthRecommendationOutcome, ProjectHealthReportStatus, ProjectHealthStage,
    };

    let Some(now_i64) = i64::try_from(now_unix_ms).ok() else {
        return ProjectHealthRecommendationOutcome::InsufficientData {
            reason: ProjectHealthInsufficientDataReason::InvalidTimestamps,
        };
    };
    let Some(now) = DateTime::<Utc>::from_timestamp_millis(now_i64) else {
        return ProjectHealthRecommendationOutcome::InsufficientData {
            reason: ProjectHealthInsufficientDataReason::InvalidTimestamps,
        };
    };
    let observation = inspect_build_report(root, now, &timestamp(now));
    let summary = &observation.summary;
    let Some(source_status) = summary.source_status else {
        return ProjectHealthRecommendationOutcome::InsufficientData {
            reason: ProjectHealthInsufficientDataReason::EvidenceNotVerified,
        };
    };
    if source_status == ProjectHealthStatus::Running {
        return ProjectHealthRecommendationOutcome::InsufficientData {
            reason: ProjectHealthInsufficientDataReason::ReportIncomplete,
        };
    }
    if !summary.fresh {
        return ProjectHealthRecommendationOutcome::InsufficientData {
            reason: ProjectHealthInsufficientDataReason::StaleReport,
        };
    }
    let Some(report_sha256) = observation
        .evidence
        .as_ref()
        .and_then(|evidence| evidence.sha256.clone())
    else {
        return ProjectHealthRecommendationOutcome::InsufficientData {
            reason: ProjectHealthInsufficientDataReason::EvidenceNotVerified,
        };
    };
    let Some(report_updated_at_unix_ms) = summary.updated_at.as_deref().and_then(timestamp_millis)
    else {
        return ProjectHealthRecommendationOutcome::InsufficientData {
            reason: ProjectHealthInsufficientDataReason::InvalidTimestamps,
        };
    };
    let report_completed_at_unix_ms = match summary.completed_at.as_deref() {
        Some(value) => match timestamp_millis(value) {
            Some(timestamp) => Some(timestamp),
            None => {
                return ProjectHealthRecommendationOutcome::InsufficientData {
                    reason: ProjectHealthInsufficientDataReason::InvalidTimestamps,
                };
            }
        },
        None => None,
    };
    let failed_stage = summary.failed_stage.map(|stage| match stage {
        ProjectHealthStageId::UiTypecheck => ProjectHealthStage::UiTypecheck,
        ProjectHealthStageId::UiLint => ProjectHealthStage::UiLint,
        ProjectHealthStageId::UiTests => ProjectHealthStage::UiTests,
        ProjectHealthStageId::RustTests => ProjectHealthStage::RustTests,
        ProjectHealthStageId::BundleBuild => ProjectHealthStage::BundleBuild,
        ProjectHealthStageId::CodeSignature => ProjectHealthStage::CodeSignature,
        ProjectHealthStageId::Install => ProjectHealthStage::Install,
        ProjectHealthStageId::Launch => ProjectHealthStage::Launch,
    });
    let status = match source_status {
        ProjectHealthStatus::Running => ProjectHealthReportStatus::Running,
        ProjectHealthStatus::Passed => ProjectHealthReportStatus::Passed,
        ProjectHealthStatus::Failed => ProjectHealthReportStatus::Failed,
    };
    let input = ProjectHealthObservationAdapterInput {
        schema_version: PROJECT_HEALTH_SCHEMA_VERSION,
        status,
        failed_stage,
        report_sha256,
        report_updated_at_unix_ms,
        report_completed_at_unix_ms,
        verified_at_unix_ms: now_unix_ms,
        verification: if summary.verification == FactVerification::Confirmed {
            EvidenceVerdict::Verified
        } else {
            EvidenceVerdict::Unverified
        },
    };
    super::recommendations::generate_project_health_recommendation(&input, now_unix_ms)
}

fn timestamp_millis(value: &str) -> Option<u64> {
    let parsed = DateTime::parse_from_rfc3339(value)
        .ok()?
        .with_timezone(&Utc);
    u64::try_from(parsed.timestamp_millis()).ok()
}

fn unverified_build_observation(
    reason: String,
    observed_at: &str,
    resource_available: bool,
) -> BuildObservation {
    let summary = unverified_build_summary(reason);
    let detail = summary
        .unverified_reason
        .clone()
        .unwrap_or_else(|| "Project-health status is unverified.".into());
    BuildObservation {
        summary,
        evidence: Some(ProjectBriefingEvidence {
            evidence_id: "project-health-report-unverified".into(),
            kind: ProjectBriefingEvidenceKind::ProjectHealthReport,
            source: PROJECT_HEALTH_RESOURCE_ID.into(),
            sha256: None,
            observed_at: observed_at.into(),
            fresh: false,
            verification: FactVerification::Unverified,
            detail,
        }),
        resource_available,
    }
}

fn validated_build_summary(
    root: &Path,
    report: ProjectHealthReportFile,
    now: DateTime<Utc>,
) -> Result<ProjectBuildReportSummary, String> {
    if report.schema_version != PROJECT_HEALTH_SCHEMA_VERSION {
        return Err(format!(
            "Unsupported project-health schema version {}.",
            report.schema_version
        ));
    }
    let started_at = parse_timestamp(&report.started_at, "started_at")?;
    let updated_at = parse_timestamp(&report.updated_at, "updated_at")?;
    if updated_at < started_at {
        return Err("Project-health updated_at precedes started_at.".into());
    }
    let completed_at = report
        .completed_at
        .as_deref()
        .map(|value| parse_timestamp(value, "completed_at"))
        .transpose()?;
    if completed_at.is_some_and(|completed| completed < updated_at) {
        return Err("Project-health completed_at precedes updated_at.".into());
    }

    let mut stages = Vec::with_capacity(STAGE_IDS.len());
    for (id, stage) in report.stages.ordered() {
        validate_stage(id, stage)?;
        stages.push(ProjectHealthStageSummary {
            stage: id,
            status: stage.status,
            started_at: stage.started_at.clone(),
            updated_at: stage.updated_at.clone(),
            completed_at: stage.completed_at.clone(),
            summary: stage.summary.clone(),
        });
    }
    validate_report_state(&report)?;

    let age_seconds = now.signed_duration_since(updated_at).num_seconds();
    let future_by = updated_at.signed_duration_since(now);
    let mut freshness_reason = None;
    if future_by > ChronoDuration::minutes(PROJECT_HEALTH_FUTURE_TOLERANCE_MINUTES) {
        freshness_reason = Some("Project-health updated_at is implausibly in the future.".into());
    } else if age_seconds > ChronoDuration::hours(PROJECT_HEALTH_MAX_AGE_HOURS).num_seconds() {
        freshness_reason = Some(format!(
            "Project-health report is stale by age: {age_seconds} seconds old."
        ));
    } else if let Some(completed) = completed_at
        && let Some(newer_source) = newest_relevant_source_after(root, completed)?
    {
        freshness_reason = Some(format!(
            "Project-health report is stale because {newer_source} changed after completion."
        ));
    }
    let unverified_reason = freshness_reason.clone().or_else(|| {
        (report.status == ProjectHealthStatus::Running)
            .then(|| "Project-health verification is still running; no pass is claimed.".into())
    });
    let verification = if unverified_reason.is_some() {
        FactVerification::Unverified
    } else {
        FactVerification::Confirmed
    };
    Ok(ProjectBuildReportSummary {
        resource_id: PROJECT_HEALTH_RESOURCE_ID.into(),
        source_status: Some(report.status),
        verification,
        fresh: freshness_reason.is_none(),
        age_seconds: Some(age_seconds.max(0)),
        unverified_reason,
        started_at: Some(report.started_at),
        updated_at: Some(report.updated_at),
        completed_at: report.completed_at,
        failed_stage: report.failed_stage,
        stages,
    })
}

fn validate_stage(id: ProjectHealthStageId, stage: &ProjectHealthStageFile) -> Result<(), String> {
    let field = id.label();
    let started_at = stage
        .started_at
        .as_deref()
        .map(|value| parse_timestamp(value, &format!("{field}.started_at")))
        .transpose()?;
    let updated_at = stage
        .updated_at
        .as_deref()
        .map(|value| parse_timestamp(value, &format!("{field}.updated_at")))
        .transpose()?;
    let completed_at = stage
        .completed_at
        .as_deref()
        .map(|value| parse_timestamp(value, &format!("{field}.completed_at")))
        .transpose()?;
    if let (Some(started), Some(updated)) = (started_at, updated_at)
        && updated < started
    {
        return Err(format!("{field}.updated_at precedes started_at."));
    }
    if let (Some(updated), Some(completed)) = (updated_at, completed_at)
        && completed < updated
    {
        return Err(format!("{field}.completed_at precedes updated_at."));
    }

    match stage.status {
        ProjectHealthStageStatus::Pending => {
            if started_at.is_some()
                || updated_at.is_some()
                || completed_at.is_some()
                || stage.summary.is_some()
            {
                return Err(format!(
                    "Pending stage {field} must have null timestamps and summary."
                ));
            }
        }
        ProjectHealthStageStatus::Running => {
            if started_at.is_none() || updated_at.is_none() || completed_at.is_some() {
                return Err(format!(
                    "Running stage {field} requires started_at and updated_at only."
                ));
            }
            validate_summary(stage.summary.as_deref(), field)?;
        }
        ProjectHealthStageStatus::Passed | ProjectHealthStageStatus::Failed => {
            if started_at.is_none() || updated_at.is_none() || completed_at.is_none() {
                return Err(format!(
                    "Terminal stage {field} requires all three timestamps."
                ));
            }
            validate_summary(stage.summary.as_deref(), field)?;
        }
    }
    Ok(())
}

fn validate_summary(summary: Option<&str>, field: &str) -> Result<(), String> {
    let summary = summary.ok_or_else(|| format!("{field}.summary is required."))?;
    if summary.is_empty()
        || summary.chars().count() > PROJECT_HEALTH_MAX_SUMMARY_CHARS
        || summary.split_whitespace().collect::<Vec<_>>().join(" ") != summary
        || summary.chars().any(char::is_control)
    {
        return Err(format!(
            "{field}.summary must be a normalized one-line value of 1-{PROJECT_HEALTH_MAX_SUMMARY_CHARS} characters."
        ));
    }
    Ok(())
}

fn validate_report_state(report: &ProjectHealthReportFile) -> Result<(), String> {
    let statuses = report.stages.ordered().map(|(_, stage)| stage.status);
    match report.status {
        ProjectHealthStatus::Running => {
            if report.completed_at.is_some() || report.failed_stage.is_some() {
                return Err("Running project-health report cannot be completed or failed.".into());
            }
            if statuses.contains(&ProjectHealthStageStatus::Failed) {
                return Err("Running project-health report contains a failed stage.".into());
            }
            validate_linear_running_stages(&statuses)?;
        }
        ProjectHealthStatus::Passed => {
            if report.completed_at.is_none() || report.failed_stage.is_some() {
                return Err(
                    "Passed project-health report requires completed_at and no failed_stage."
                        .into(),
                );
            }
            if statuses
                .iter()
                .any(|status| *status != ProjectHealthStageStatus::Passed)
            {
                return Err(
                    "Passed project-health report requires all eight stages to pass.".into(),
                );
            }
        }
        ProjectHealthStatus::Failed => {
            let failed_stage = report
                .failed_stage
                .ok_or_else(|| "Failed project-health report requires failed_stage.".to_string())?;
            if report.completed_at.is_none() {
                return Err("Failed project-health report requires completed_at.".into());
            }
            if report.stages.get(failed_stage).status != ProjectHealthStageStatus::Failed {
                return Err("failed_stage does not identify the failed stage.".into());
            }
            let failed_index = STAGE_IDS
                .iter()
                .position(|candidate| *candidate == failed_stage)
                .expect("fixed stage is present");
            for (index, status) in statuses.iter().enumerate() {
                let expected = if index < failed_index {
                    ProjectHealthStageStatus::Passed
                } else if index == failed_index {
                    ProjectHealthStageStatus::Failed
                } else {
                    ProjectHealthStageStatus::Pending
                };
                if *status != expected {
                    return Err(
                        "Failed project-health stages are not in deterministic pipeline order."
                            .into(),
                    );
                }
            }
        }
    }
    Ok(())
}

fn validate_linear_running_stages(statuses: &[ProjectHealthStageStatus; 8]) -> Result<(), String> {
    let mut phase = 0_u8;
    let mut running_count = 0_u8;
    for status in statuses {
        match status {
            ProjectHealthStageStatus::Passed if phase == 0 => {}
            ProjectHealthStageStatus::Running if phase <= 1 => {
                phase = 1;
                running_count += 1;
            }
            ProjectHealthStageStatus::Pending => phase = 2,
            _ => {
                return Err(
                    "Running project-health stages are not in deterministic pipeline order.".into(),
                );
            }
        }
    }
    if running_count > 1 {
        return Err("Running project-health report contains multiple running stages.".into());
    }
    Ok(())
}

fn newest_relevant_source_after(
    root: &Path,
    completed_at: DateTime<Utc>,
) -> Result<Option<String>, String> {
    let completed_at = u64::try_from(completed_at.timestamp())
        .ok()
        .and_then(|seconds| SystemTime::UNIX_EPOCH.checked_add(Duration::from_secs(seconds)))
        .ok_or_else(|| {
            "Project-health completed_at cannot be compared to source files.".to_string()
        })?;
    let mut newest: Option<(SystemTime, String)> = None;
    let mut entries = 0_usize;
    for relative in ["apps", "crates"] {
        scan_source_tree(
            root,
            &root.join(relative),
            completed_at,
            &mut entries,
            &mut newest,
        )?;
    }
    for relative in [
        "Cargo.toml",
        "Cargo.lock",
        "package.json",
        "package-lock.json",
        "pnpm-lock.yaml",
        "yarn.lock",
        "script/build_and_run.sh",
    ] {
        let path = root.join(relative);
        if path.exists() {
            note_newer_source(root, &path, completed_at, &mut entries, &mut newest)?;
        }
    }
    Ok(newest.map(|(_, relative)| relative))
}

fn scan_source_tree(
    root: &Path,
    directory: &Path,
    completed_at: SystemTime,
    entries: &mut usize,
    newest: &mut Option<(SystemTime, String)>,
) -> Result<(), String> {
    let metadata = match fs::symlink_metadata(directory) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => {
            return Err(format!(
                "Could not inspect source freshness for {}: {error}",
                directory.display()
            ));
        }
    };
    if metadata.file_type().is_symlink() {
        return Err("Source freshness scan encountered a symlinked source directory.".into());
    }
    for entry in fs::read_dir(directory).map_err(|error| {
        format!(
            "Could not read source directory {}: {error}",
            directory.display()
        )
    })? {
        *entries = entries.saturating_add(1);
        if *entries > MAX_SOURCE_SCAN_ENTRIES {
            return Err("Source freshness scan exceeded its bounded entry limit.".into());
        }
        let entry = entry.map_err(|error| format!("Could not inspect a source entry: {error}"))?;
        let path = entry.path();
        let file_type = entry
            .file_type()
            .map_err(|error| format!("Could not inspect source entry type: {error}"))?;
        let name = entry.file_name();
        if ignored_source_directory(&name.to_string_lossy())
            && (file_type.is_dir() || file_type.is_symlink())
        {
            continue;
        }
        if file_type.is_symlink() {
            return Err("Source freshness scan encountered a symlinked source entry.".into());
        }
        if file_type.is_dir() {
            scan_source_tree(root, &path, completed_at, entries, newest)?;
        } else if file_type.is_file() {
            note_newer_source(root, &path, completed_at, entries, newest)?;
        }
    }
    Ok(())
}

fn ignored_source_directory(name: &str) -> bool {
    matches!(
        name,
        "target"
            | "artifacts"
            | ".git"
            | "node_modules"
            | "dist"
            | "build"
            | ".venv"
            | "__pycache__"
            | ".pytest_cache"
            | "coverage"
    )
}

fn note_newer_source(
    root: &Path,
    path: &Path,
    completed_at: SystemTime,
    entries: &mut usize,
    newest: &mut Option<(SystemTime, String)>,
) -> Result<(), String> {
    *entries = entries.saturating_add(1);
    if *entries > MAX_SOURCE_SCAN_ENTRIES {
        return Err("Source freshness scan exceeded its bounded entry limit.".into());
    }
    let metadata = fs::symlink_metadata(path)
        .map_err(|error| format!("Could not inspect source file freshness: {error}"))?;
    if metadata.file_type().is_symlink() || !metadata.is_file() {
        return Err("A fixed source-freshness input is not a safe regular file.".into());
    }
    let modified = metadata
        .modified()
        .map_err(|error| format!("Could not read source file modification time: {error}"))?;
    if modified <= completed_at {
        return Ok(());
    }
    let relative = path
        .strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .into_owned();
    if newest
        .as_ref()
        .is_none_or(|(current, _)| modified > *current)
    {
        *newest = Some((modified, relative));
    }
    Ok(())
}

fn parse_timestamp(value: &str, field: &str) -> Result<DateTime<Utc>, String> {
    let parsed = DateTime::parse_from_rfc3339(value)
        .map_err(|_| format!("{field} must be an RFC3339 UTC timestamp."))?
        .with_timezone(&Utc);
    if timestamp(parsed) != value {
        return Err(format!(
            "{field} must use UTC second precision YYYY-MM-DDTHH:MM:SSZ."
        ));
    }
    Ok(parsed)
}

fn timestamp(value: DateTime<Utc>) -> String {
    value.to_rfc3339_opts(SecondsFormat::Secs, true)
}

fn unverified_build_summary(reason: String) -> ProjectBuildReportSummary {
    ProjectBuildReportSummary {
        resource_id: PROJECT_HEALTH_RESOURCE_ID.into(),
        source_status: None,
        verification: FactVerification::Unverified,
        fresh: false,
        age_seconds: None,
        unverified_reason: Some(bounded_detail(&reason)),
        started_at: None,
        updated_at: None,
        completed_at: None,
        failed_stage: None,
        stages: Vec::new(),
    }
}

fn build_fact_summary(summary: &ProjectBuildReportSummary) -> String {
    match (summary.verification, summary.source_status) {
        (FactVerification::Confirmed, Some(ProjectHealthStatus::Passed)) => {
            "All eight fixed project-health stages passed with fresh evidence.".into()
        }
        (FactVerification::Confirmed, Some(ProjectHealthStatus::Failed)) => format!(
            "Project-health verification failed at {}.",
            summary
                .failed_stage
                .map(ProjectHealthStageId::label)
                .unwrap_or("an unknown stage")
        ),
        _ => summary
            .unverified_reason
            .clone()
            .unwrap_or_else(|| "Project-health status is unverified.".into()),
    }
}

fn runtime_evidence(runtime: &ProjectRuntimeSummary, observed_at: &str) -> ProjectBriefingEvidence {
    let material = format!(
        "{}:{}:{}:{}",
        runtime.runtime_status,
        runtime.kernel_status,
        runtime.application_state,
        runtime.snapshot_revision
    );
    let digest = format!("{:x}", Sha256::digest(material.as_bytes()));
    ProjectBriefingEvidence {
        evidence_id: format!("runtime-snapshot-{}", &digest[..16]),
        kind: ProjectBriefingEvidenceKind::RuntimeSnapshot,
        source: "eevee_runtime.snapshot".into(),
        sha256: Some(digest),
        observed_at: observed_at.into(),
        fresh: true,
        verification: FactVerification::Confirmed,
        detail: "Runtime, Kernel, and application state were read from the live Rust snapshot."
            .into(),
    }
}

fn validated_health_report_path(root: &Path) -> Result<PathBuf, String> {
    let canonical_root = fs::canonicalize(root)
        .map_err(|_| "The fixed Eevee repository root is unavailable.".to_string())?;
    let raw = root.join(PROJECT_HEALTH_RELATIVE_PATH);
    let metadata = fs::symlink_metadata(&raw)
        .map_err(|_| "The fixed Eevee project-health report is missing.".to_string())?;
    if metadata.file_type().is_symlink() || !metadata.is_file() {
        return Err("The fixed Eevee project-health report is not a safe regular file.".into());
    }
    if metadata.len() > PROJECT_HEALTH_MAX_BYTES {
        return Err("The fixed Eevee project-health report exceeds its size limit.".into());
    }
    let canonical = fs::canonicalize(&raw)
        .map_err(|_| "The fixed Eevee project-health report could not be resolved.".to_string())?;
    let expected = canonical_root.join(PROJECT_HEALTH_RELATIVE_PATH);
    if canonical != expected || !canonical.starts_with(&canonical_root) {
        return Err("The fixed Eevee project-health report escaped its allowlisted root.".into());
    }
    Ok(canonical)
}

#[cfg(test)]
fn resolve_health_resource_request(resource_id: &str, root: &Path) -> Result<PathBuf, String> {
    if resource_id != PROJECT_HEALTH_RESOURCE_ID {
        return Err("Only Eevee's fixed project-health report can be revealed.".into());
    }
    validated_health_report_path(root)
}

fn read_bounded_report(path: &Path) -> Result<Vec<u8>, String> {
    let bytes = fs::read(path)
        .map_err(|error| format!("The fixed project-health report could not be read: {error}"))?;
    if bytes.len() as u64 > PROJECT_HEALTH_MAX_BYTES {
        return Err("The fixed Eevee project-health report exceeds its size limit.".into());
    }
    Ok(bytes)
}

fn validated_health_report_sha256(root: &Path) -> Result<String, String> {
    let path = validated_health_report_path(root)?;
    let bytes = read_bounded_report(&path)?;
    Ok(format!("{:x}", Sha256::digest(bytes)))
}

fn reveal_receipt(
    resource_id: &str,
    observation: FinderRevealObservation,
    resource_sha256: Option<String>,
) -> ProjectHealthResourceRevealReceipt {
    let (status, accepted, verified, detail) = match observation {
        FinderRevealObservation::OpenedVerified(detail) => (
            ProjectHealthResourceRevealStatus::OpenedVerified,
            true,
            true,
            detail,
        ),
        FinderRevealObservation::OpenedUnverified(detail) => (
            ProjectHealthResourceRevealStatus::OpenedUnverified,
            true,
            false,
            detail,
        ),
        FinderRevealObservation::AwaitingApproval(detail) => (
            ProjectHealthResourceRevealStatus::AwaitingApproval,
            false,
            false,
            detail,
        ),
        FinderRevealObservation::Failed(detail) => (
            ProjectHealthResourceRevealStatus::Failed,
            false,
            false,
            detail,
        ),
    };
    ProjectHealthResourceRevealReceipt {
        schema_version: "eevee.project_health_resource_reveal/v1".into(),
        resource_id: resource_id.into(),
        status,
        application: "Finder".into(),
        finder_request_accepted: accepted,
        exact_selection_verified: verified,
        resource_sha256,
        detail: bounded_detail(&detail),
    }
}

fn window_focus_receipt(visible: bool, minimized: bool, focused: bool) -> EeveeWindowFocusReceipt {
    EeveeWindowFocusReceipt {
        schema_version: "eevee.window_focus/v1".into(),
        window_label: "main".into(),
        status: if visible && !minimized && focused {
            EeveeWindowFocusStatus::Focused
        } else {
            EeveeWindowFocusStatus::FocusUnverified
        },
        visible,
        minimized,
        focused,
    }
}

fn bounded_detail(value: &str) -> String {
    let normalized = value.split_whitespace().collect::<Vec<_>>().join(" ");
    let bounded = normalized
        .chars()
        .take(PROJECT_HEALTH_MAX_SUMMARY_CHARS)
        .collect::<String>();
    if bounded.is_empty() {
        "No additional detail was available.".into()
    } else {
        bounded
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64, Ordering};

    use chrono::TimeZone;
    use serde_json::{Value, json};

    use super::*;

    static TEST_COUNTER: AtomicU64 = AtomicU64::new(1);

    struct TestDirectory(PathBuf);

    impl TestDirectory {
        fn new(label: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "eevee-project-briefing-{label}-{}-{}",
                std::process::id(),
                TEST_COUNTER.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir_all(path.join("apps/desktop")).unwrap();
            fs::create_dir_all(path.join("artifacts/project-health")).unwrap();
            fs::write(path.join("Cargo.toml"), "[workspace]\n").unwrap();
            fs::write(
                path.join("apps/desktop/Cargo.toml"),
                "[package]\nname='test'\nversion='0.1.0'\n",
            )
            .unwrap();
            Self(path)
        }
    }

    impl Drop for TestDirectory {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn runtime_summary() -> ProjectRuntimeSummary {
        ProjectRuntimeSummary {
            runtime_status: "ready".into(),
            kernel_status: "ready".into(),
            application_state: "idle".into(),
            snapshot_revision: 42,
            verification: FactVerification::Confirmed,
        }
    }

    fn report_payload(status: ProjectHealthStatus, now: DateTime<Utc>) -> Value {
        let started = timestamp(now - ChronoDuration::minutes(10));
        let updated = timestamp(now);
        let terminal = status != ProjectHealthStatus::Running;
        let stage = |stage_status: ProjectHealthStageStatus| match stage_status {
            ProjectHealthStageStatus::Pending => json!({
                "status":"pending",
                "started_at":null,
                "updated_at":null,
                "completed_at":null,
                "summary":null
            }),
            ProjectHealthStageStatus::Running => json!({
                "status":"running",
                "started_at":started,
                "updated_at":updated,
                "completed_at":null,
                "summary":"Verification is running."
            }),
            ProjectHealthStageStatus::Passed => json!({
                "status":"passed",
                "started_at":started,
                "updated_at":updated,
                "completed_at":updated,
                "summary":"Verification passed."
            }),
            ProjectHealthStageStatus::Failed => json!({
                "status":"failed",
                "started_at":started,
                "updated_at":updated,
                "completed_at":updated,
                "summary":"Verification failed."
            }),
        };
        let stage_status = if status == ProjectHealthStatus::Passed {
            ProjectHealthStageStatus::Passed
        } else {
            ProjectHealthStageStatus::Pending
        };
        let mut stages = serde_json::Map::new();
        for id in STAGE_IDS {
            stages.insert(id.label().into(), stage(stage_status));
        }
        if status == ProjectHealthStatus::Running {
            stages.insert(
                ProjectHealthStageId::UiTypecheck.label().into(),
                stage(ProjectHealthStageStatus::Running),
            );
        } else if status == ProjectHealthStatus::Failed {
            stages.insert(
                ProjectHealthStageId::UiTypecheck.label().into(),
                stage(ProjectHealthStageStatus::Failed),
            );
        }
        let failed_stage = (status == ProjectHealthStatus::Failed).then_some("ui_typecheck");
        json!({
            "schema_version":1,
            "status":match status {
                ProjectHealthStatus::Running => "running",
                ProjectHealthStatus::Passed => "passed",
                ProjectHealthStatus::Failed => "failed",
            },
            "started_at":started,
            "updated_at":updated,
            "completed_at":terminal.then_some(updated),
            "failed_stage":failed_stage,
            "stages":stages
        })
    }

    fn write_report(directory: &TestDirectory, payload: &Value) {
        fs::write(
            directory.0.join(PROJECT_HEALTH_RELATIVE_PATH),
            serde_json::to_vec_pretty(payload).unwrap(),
        )
        .unwrap();
    }

    #[test]
    fn fresh_complete_report_produces_verified_healthy_facts() {
        let directory = TestDirectory::new("passed");
        let now = Utc::now() + ChronoDuration::seconds(2);
        write_report(
            &directory,
            &report_payload(ProjectHealthStatus::Passed, now),
        );

        let briefing =
            project_status_briefing_from_root(&directory.0, runtime_summary(), now, false);

        assert_eq!(
            briefing.overall_status,
            ProjectBriefingOverallStatus::VerifiedHealthy
        );
        assert_eq!(
            briefing.build_report.verification,
            FactVerification::Confirmed
        );
        assert_eq!(briefing.build_report.stages.len(), 8);
        assert_eq!(
            briefing.build_report.stages[0].stage,
            ProjectHealthStageId::UiTypecheck
        );
        assert!(briefing.supporting_resource.available);
        assert_eq!(briefing.evidence.len(), 3);
    }

    #[test]
    fn running_report_is_fresh_but_unverified() {
        let directory = TestDirectory::new("running");
        let now = Utc::now() + ChronoDuration::seconds(2);
        write_report(
            &directory,
            &report_payload(ProjectHealthStatus::Running, now),
        );

        let briefing =
            project_status_briefing_from_root(&directory.0, runtime_summary(), now, false);

        assert_eq!(
            briefing.overall_status,
            ProjectBriefingOverallStatus::Unverified
        );
        assert!(briefing.build_report.fresh);
        assert_eq!(
            briefing.build_report.verification,
            FactVerification::Unverified
        );
        assert!(
            briefing
                .build_report
                .unverified_reason
                .as_deref()
                .unwrap()
                .contains("still running")
        );
    }

    #[test]
    fn fresh_failed_report_produces_verified_unhealthy_fact() {
        let directory = TestDirectory::new("failed");
        let now = Utc::now() + ChronoDuration::seconds(2);
        write_report(
            &directory,
            &report_payload(ProjectHealthStatus::Failed, now),
        );

        let briefing =
            project_status_briefing_from_root(&directory.0, runtime_summary(), now, false);

        assert_eq!(
            briefing.overall_status,
            ProjectBriefingOverallStatus::VerifiedUnhealthy
        );
        assert_eq!(
            briefing.build_report.source_status,
            Some(ProjectHealthStatus::Failed)
        );
        assert_eq!(
            briefing.build_report.verification,
            FactVerification::Confirmed
        );
        assert_eq!(
            briefing.build_report.failed_stage,
            Some(ProjectHealthStageId::UiTypecheck)
        );
        let build_fact = briefing
            .facts
            .iter()
            .find(|fact| fact.fact_id == ProjectFactId::Build)
            .unwrap();
        assert_eq!(build_fact.health, FactHealth::Unhealthy);
        assert_eq!(build_fact.verification, FactVerification::Confirmed);
    }

    #[test]
    fn verified_project_health_adapter_produces_only_evidence_backed_outcomes() {
        use crate::recommendations::{
            ProjectHealthInsufficientDataReason, ProjectHealthRecommendationOutcome,
        };

        let failed = TestDirectory::new("recommendation-failed");
        let now = Utc::now() + ChronoDuration::seconds(2);
        write_report(&failed, &report_payload(ProjectHealthStatus::Failed, now));
        let outcome = project_health_recommendation_from_root(
            &failed.0,
            u64::try_from(now.timestamp_millis()).unwrap(),
        );
        let ProjectHealthRecommendationOutcome::Candidate { candidate } = outcome else {
            panic!("fresh verified failure should yield a candidate");
        };
        assert_eq!(
            candidate.proposed_action.as_ref().unwrap().tool_id,
            "eevee.runtime.inspect"
        );
        assert!(candidate.evidence.iter().all(|evidence| {
            evidence.verdict == EvidenceVerdict::Verified && evidence.basis == EvidenceBasis::Direct
        }));

        let passed = TestDirectory::new("recommendation-passed");
        write_report(&passed, &report_payload(ProjectHealthStatus::Passed, now));
        assert!(matches!(
            project_health_recommendation_from_root(
                &passed.0,
                u64::try_from(now.timestamp_millis()).unwrap(),
            ),
            ProjectHealthRecommendationOutcome::NoMeaningfulRecommendation { .. }
        ));

        let stale = TestDirectory::new("recommendation-stale");
        let old = now - ChronoDuration::hours(25);
        write_report(&stale, &report_payload(ProjectHealthStatus::Failed, old));
        assert_eq!(
            project_health_recommendation_from_root(
                &stale.0,
                u64::try_from(now.timestamp_millis()).unwrap(),
            ),
            ProjectHealthRecommendationOutcome::InsufficientData {
                reason: ProjectHealthInsufficientDataReason::StaleReport,
            }
        );
    }

    #[test]
    fn old_or_source_superseded_pass_is_unverified() {
        let directory = TestDirectory::new("stale");
        let now = Utc::now();
        let old = now - ChronoDuration::hours(25);
        write_report(
            &directory,
            &report_payload(ProjectHealthStatus::Passed, old),
        );
        let old_briefing =
            project_status_briefing_from_root(&directory.0, runtime_summary(), now, false);
        assert_eq!(
            old_briefing.build_report.verification,
            FactVerification::Unverified
        );
        assert!(
            old_briefing
                .build_report
                .unverified_reason
                .as_deref()
                .unwrap()
                .contains("stale")
        );

        let completed = now - ChronoDuration::minutes(1);
        write_report(
            &directory,
            &report_payload(ProjectHealthStatus::Passed, completed),
        );
        fs::write(
            directory.0.join("apps/desktop/newer.rs"),
            "fn changed_after_health_report() {}\n",
        )
        .unwrap();
        let changed_briefing =
            project_status_briefing_from_root(&directory.0, runtime_summary(), now, false);
        assert_eq!(
            changed_briefing.build_report.verification,
            FactVerification::Unverified
        );
        assert!(
            changed_briefing
                .build_report
                .unverified_reason
                .as_deref()
                .unwrap()
                .contains("apps/desktop/newer.rs")
        );
    }

    #[test]
    fn malformed_or_missing_report_never_claims_pass() {
        let missing = TestDirectory::new("missing");
        let now = Utc::now();
        let missing_briefing =
            project_status_briefing_from_root(&missing.0, runtime_summary(), now, false);
        assert_eq!(
            missing_briefing.build_report.verification,
            FactVerification::Unverified
        );
        assert!(!missing_briefing.supporting_resource.available);
        let missing_build_fact = missing_briefing
            .facts
            .iter()
            .find(|fact| fact.fact_id == ProjectFactId::Build)
            .unwrap();
        assert_eq!(
            missing_build_fact.evidence_ids,
            ["project-health-report-unverified"]
        );
        let missing_evidence = missing_briefing
            .evidence
            .iter()
            .find(|evidence| evidence.evidence_id == "project-health-report-unverified")
            .unwrap();
        assert_eq!(missing_evidence.verification, FactVerification::Unverified);
        assert!(missing_evidence.sha256.is_none());
        assert!(
            !missing_evidence
                .detail
                .contains(missing.0.to_string_lossy().as_ref())
        );

        let malformed = TestDirectory::new("malformed");
        let mut payload = report_payload(ProjectHealthStatus::Passed, now);
        payload["stages"]["ui_tests"]["summary"] = json!("not\none line");
        write_report(&malformed, &payload);
        let malformed_briefing =
            project_status_briefing_from_root(&malformed.0, runtime_summary(), now, false);
        assert_eq!(
            malformed_briefing.build_report.verification,
            FactVerification::Unverified
        );
        assert!(malformed_briefing.supporting_resource.available);
        assert!(
            malformed_briefing
                .build_report
                .unverified_reason
                .as_deref()
                .unwrap()
                .contains("normalized one-line")
        );
    }

    #[test]
    fn missing_repository_is_bound_to_categorical_unverified_evidence() {
        let directory = TestDirectory::new("missing-repository");
        let missing_root = directory.0.join("does-not-exist");
        let briefing =
            project_status_briefing_from_root(&missing_root, runtime_summary(), Utc::now(), false);

        let repository_fact = briefing
            .facts
            .iter()
            .find(|fact| fact.fact_id == ProjectFactId::Repository)
            .unwrap();
        assert_eq!(repository_fact.evidence_ids, ["repository-root-unverified"]);
        let evidence = briefing
            .evidence
            .iter()
            .find(|evidence| evidence.evidence_id == "repository-root-unverified")
            .unwrap();
        assert_eq!(evidence.source, EEVEE_REPOSITORY_ROOT_ID);
        assert_eq!(evidence.verification, FactVerification::Unverified);
        assert!(evidence.sha256.is_none());
        assert!(
            !evidence
                .detail
                .contains(missing_root.to_string_lossy().as_ref())
        );
    }

    #[test]
    fn resource_resolution_is_fixed_and_receipts_are_honest() {
        let directory = TestDirectory::new("resource");
        let now = Utc::now();
        write_report(
            &directory,
            &report_payload(ProjectHealthStatus::Passed, now),
        );
        assert!(resolve_health_resource_request(PROJECT_HEALTH_RESOURCE_ID, &directory.0).is_ok());
        let rejected = resolve_health_resource_request("/tmp/anything", &directory.0).unwrap_err();
        assert_eq!(
            rejected,
            "Only Eevee's fixed project-health report can be revealed."
        );
        assert!(!rejected.contains("/tmp/anything"));

        let verified = reveal_receipt(
            PROJECT_HEALTH_RESOURCE_ID,
            FinderRevealObservation::OpenedVerified("selected".into()),
            Some("a".repeat(64)),
        );
        assert_eq!(
            verified.status,
            ProjectHealthResourceRevealStatus::OpenedVerified
        );
        assert!(verified.finder_request_accepted);
        assert!(verified.exact_selection_verified);

        let unverified = reveal_receipt(
            PROJECT_HEALTH_RESOURCE_ID,
            FinderRevealObservation::OpenedUnverified("not observed".into()),
            None,
        );
        assert_eq!(
            unverified.status,
            ProjectHealthResourceRevealStatus::OpenedUnverified
        );
        assert!(unverified.finder_request_accepted);
        assert!(!unverified.exact_selection_verified);

        let awaiting_approval = reveal_receipt(
            PROJECT_HEALTH_RESOURCE_ID,
            FinderRevealObservation::AwaitingApproval("waiting".into()),
            Some("b".repeat(64)),
        );
        assert_eq!(
            awaiting_approval.status,
            ProjectHealthResourceRevealStatus::AwaitingApproval
        );
        assert!(!awaiting_approval.finder_request_accepted);
        assert!(!awaiting_approval.exact_selection_verified);
        assert_eq!(
            serde_json::to_value(&awaiting_approval).unwrap()["status"],
            "awaiting_approval"
        );

        let failed = reveal_receipt(
            "rejected-resource-id",
            FinderRevealObservation::Failed("rejected".into()),
            None,
        );
        assert_eq!(failed.status, ProjectHealthResourceRevealStatus::Failed);
        assert!(!failed.finder_request_accepted);
        assert!(!failed.exact_selection_verified);
    }

    #[cfg(unix)]
    #[test]
    fn health_report_symlink_is_rejected() {
        use std::os::unix::fs::symlink;

        let directory = TestDirectory::new("symlink");
        let outside = directory.0.join("outside.json");
        fs::write(&outside, "{}").unwrap();
        symlink(&outside, directory.0.join(PROJECT_HEALTH_RELATIVE_PATH)).unwrap();
        assert!(validated_health_report_path(&directory.0).is_err());
        assert!(validated_health_report_sha256(&directory.0).is_err());

        let briefing = project_health_evidence_briefing_from_root(&directory.0, 42);
        assert_eq!(
            briefing.items[0].strongest_evidence.basis,
            EvidenceBasis::Unverified
        );
        assert_eq!(
            briefing.items[0].strongest_evidence.confidence_basis_points,
            0
        );
    }

    #[cfg(unix)]
    #[test]
    fn source_symlink_prevents_a_verified_pass() {
        use std::os::unix::fs::symlink;

        let directory = TestDirectory::new("source-symlink");
        let now = Utc::now() + ChronoDuration::seconds(2);
        write_report(
            &directory,
            &report_payload(ProjectHealthStatus::Passed, now),
        );
        let outside = directory.0.join("outside.rs");
        fs::write(&outside, "fn outside() {}\n").unwrap();
        symlink(&outside, directory.0.join("apps/desktop/linked.rs")).unwrap();

        let briefing =
            project_status_briefing_from_root(&directory.0, runtime_summary(), now, false);

        assert_eq!(
            briefing.build_report.verification,
            FactVerification::Unverified
        );
        assert!(
            briefing
                .build_report
                .unverified_reason
                .as_deref()
                .unwrap()
                .contains("symlinked source entry")
        );
    }

    #[test]
    fn focus_receipt_never_claims_focus_without_observation() {
        assert_eq!(
            window_focus_receipt(true, false, true).status,
            EeveeWindowFocusStatus::Focused
        );
        assert_eq!(
            window_focus_receipt(true, false, false).status,
            EeveeWindowFocusStatus::FocusUnverified
        );
        assert_eq!(
            window_focus_receipt(false, true, false).status,
            EeveeWindowFocusStatus::FocusUnverified
        );
    }

    #[test]
    fn timestamp_contract_rejects_offsets_and_fractional_seconds() {
        assert!(parse_timestamp("2026-07-26T12:00:00Z", "test").is_ok());
        assert!(parse_timestamp("2026-07-26T12:00:00.001Z", "test").is_err());
        assert!(parse_timestamp("2026-07-26T08:00:00-04:00", "test").is_err());
        assert!(
            Utc.with_ymd_and_hms(2026, 7, 26, 12, 0, 0)
                .single()
                .is_some()
        );
    }
}
