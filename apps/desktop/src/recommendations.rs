#![cfg_attr(not(test), allow(dead_code))]

use eevee_actions::{
    EvidenceBasis, EvidenceConfidence, EvidenceId, EvidenceReference, EvidenceSource,
    EvidenceVerdict, RecommendationActionIntent, RecommendationCandidate, RecommendationCategory,
    RecommendationClaimBasis, RecommendationConfidence, RecommendationDomain, RecommendationId,
    RecommendationRankingSignals, RecommendationUrgency,
};
use serde::{Deserialize, Serialize};
use serde_json::json;

const PROJECT_HEALTH_SCHEMA_VERSION: u16 = 1;
const PROJECT_HEALTH_ARTIFACT: &str = "artifacts/project-health/latest.json";
const PROJECT_HEALTH_REPORT_MAX_AGE_MS: u64 = 24 * 60 * 60 * 1_000;
const SHA256_HEX_LENGTH: usize = 64;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ProjectHealthReportStatus {
    Running,
    Passed,
    Failed,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ProjectHealthStage {
    UiTypecheck,
    UiLint,
    UiTests,
    RustTests,
    BundleBuild,
    CodeSignature,
    Install,
    Launch,
}

impl ProjectHealthStage {
    const fn identifier(self) -> &'static str {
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

    const fn display_name(self) -> &'static str {
        match self {
            Self::UiTypecheck => "UI typecheck",
            Self::UiLint => "UI lint",
            Self::UiTests => "UI tests",
            Self::RustTests => "Rust tests",
            Self::BundleBuild => "application bundle build",
            Self::CodeSignature => "code-signature verification",
            Self::Install => "application installation",
            Self::Launch => "installed application launch",
        }
    }
}

/// Sanitized output of the project-health report adapter. It deliberately
/// accepts no report body, command output, raw logs, filesystem paths, or
/// credentials.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ProjectHealthObservationAdapterInput {
    pub schema_version: u16,
    pub status: ProjectHealthReportStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failed_stage: Option<ProjectHealthStage>,
    pub report_sha256: String,
    pub report_updated_at_unix_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub report_completed_at_unix_ms: Option<u64>,
    pub verified_at_unix_ms: u64,
    pub verification: EvidenceVerdict,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ProjectHealthInsufficientDataReason {
    UnsupportedSchema,
    InvalidDigest,
    InvalidTimestamps,
    ContradictoryStatus,
    ReportIncomplete,
    EvidenceNotVerified,
    StaleReport,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub(crate) enum ProjectHealthRecommendationOutcome {
    Candidate {
        candidate: Box<RecommendationCandidate>,
    },
    NoMeaningfulRecommendation {
        report_sha256: String,
    },
    InsufficientData {
        reason: ProjectHealthInsufficientDataReason,
    },
}

impl ProjectHealthRecommendationOutcome {
    pub(crate) fn material_fingerprint(&self) -> String {
        match self {
            Self::Candidate { candidate } => candidate
                .evidence
                .first()
                .map(|evidence| evidence.material_fingerprint.clone())
                .unwrap_or_else(|| "project-health:candidate-without-evidence".into()),
            Self::NoMeaningfulRecommendation { report_sha256 } => {
                format!("sha256:{report_sha256}")
            }
            Self::InsufficientData { reason } => {
                format!("project-health:insufficient:{}", reason.identifier())
            }
        }
    }
}

impl ProjectHealthInsufficientDataReason {
    const fn identifier(self) -> &'static str {
        match self {
            Self::UnsupportedSchema => "unsupported_schema",
            Self::InvalidDigest => "invalid_digest",
            Self::InvalidTimestamps => "invalid_timestamps",
            Self::ContradictoryStatus => "contradictory_status",
            Self::ReportIncomplete => "report_incomplete",
            Self::EvidenceNotVerified => "evidence_not_verified",
            Self::StaleReport => "stale_report",
        }
    }
}

pub(crate) fn generate_project_health_recommendation(
    observation: &ProjectHealthObservationAdapterInput,
    now_unix_ms: u64,
) -> ProjectHealthRecommendationOutcome {
    if observation.schema_version != PROJECT_HEALTH_SCHEMA_VERSION {
        return insufficient(ProjectHealthInsufficientDataReason::UnsupportedSchema);
    }
    if !is_lowercase_sha256(&observation.report_sha256) {
        return insufficient(ProjectHealthInsufficientDataReason::InvalidDigest);
    }
    if observation.report_updated_at_unix_ms == 0
        || observation.verified_at_unix_ms == 0
        || observation.report_updated_at_unix_ms > observation.verified_at_unix_ms
        || observation.verified_at_unix_ms > now_unix_ms
        || observation
            .report_completed_at_unix_ms
            .is_some_and(|completed| {
                completed == 0 || completed > observation.report_updated_at_unix_ms
            })
    {
        return insufficient(ProjectHealthInsufficientDataReason::InvalidTimestamps);
    }
    if observation.verification != EvidenceVerdict::Verified {
        return insufficient(ProjectHealthInsufficientDataReason::EvidenceNotVerified);
    }
    if now_unix_ms.saturating_sub(observation.report_updated_at_unix_ms)
        >= PROJECT_HEALTH_REPORT_MAX_AGE_MS
    {
        return insufficient(ProjectHealthInsufficientDataReason::StaleReport);
    }

    match (
        observation.status,
        observation.failed_stage,
        observation.report_completed_at_unix_ms,
    ) {
        (ProjectHealthReportStatus::Running, None, None) => {
            insufficient(ProjectHealthInsufficientDataReason::ReportIncomplete)
        }
        (ProjectHealthReportStatus::Running, _, _)
        | (ProjectHealthReportStatus::Passed, Some(_), _)
        | (ProjectHealthReportStatus::Passed, None, None)
        | (ProjectHealthReportStatus::Failed, None, _)
        | (ProjectHealthReportStatus::Failed, Some(_), None) => {
            insufficient(ProjectHealthInsufficientDataReason::ContradictoryStatus)
        }
        (ProjectHealthReportStatus::Passed, None, Some(_)) => {
            ProjectHealthRecommendationOutcome::NoMeaningfulRecommendation {
                report_sha256: observation.report_sha256.clone(),
            }
        }
        (ProjectHealthReportStatus::Failed, Some(stage), Some(_)) => {
            match failed_project_health_candidate(observation, stage) {
                Ok(candidate) => ProjectHealthRecommendationOutcome::Candidate {
                    candidate: Box::new(candidate),
                },
                Err(_) => insufficient(ProjectHealthInsufficientDataReason::ContradictoryStatus),
            }
        }
    }
}

fn insufficient(reason: ProjectHealthInsufficientDataReason) -> ProjectHealthRecommendationOutcome {
    ProjectHealthRecommendationOutcome::InsufficientData { reason }
}

fn failed_project_health_candidate(
    observation: &ProjectHealthObservationAdapterInput,
    failed_stage: ProjectHealthStage,
) -> Result<RecommendationCandidate, String> {
    let stage_id = failed_stage.identifier();
    let digest = &observation.report_sha256;
    let material_fingerprint = format!("sha256:{digest}");
    let candidate = RecommendationCandidate {
        id: RecommendationId::new(format!("project-health-{stage_id}-{}", &digest[..16]))?,
        subject_key: format!("project.health.{stage_id}"),
        title: format!("Inspect failed {}", failed_stage.display_name()),
        summary: format!("The latest verified project-health report records {stage_id} as failed."),
        rationale: format!(
            "Inspect Eevee's current runtime state and the verified {stage_id} report before choosing a repair."
        ),
        evidence: vec![eevee_actions::RecommendationEvidence {
            id: EvidenceId::new("project-health-report")?,
            source: EvidenceSource::Test {
                suite: "eevee-project-health".into(),
                run_id: format!("report-{}", &digest[..16]),
            },
            summary: format!(
                "The bounded project-health acceptance report directly marks {stage_id} as failed."
            ),
            observed_at_unix_ms: observation.verified_at_unix_ms,
            verdict: EvidenceVerdict::Verified,
            basis: EvidenceBasis::Direct,
            confidence: EvidenceConfidence {
                basis_points: 10_000,
                rationale: "Direct verified acceptance-report artifact".into(),
            },
            claim_basis: RecommendationClaimBasis::Observation,
            causal_method: None,
            metric_comparison: None,
            material_fingerprint,
            references: vec![EvidenceReference::Artifact {
                locator: PROJECT_HEALTH_ARTIFACT.into(),
                digest: Some(format!("sha256:{digest}")),
            }],
        }],
        confidence: RecommendationConfidence::High,
        urgency: RecommendationUrgency::High,
        category: RecommendationCategory::Risk,
        domain: RecommendationDomain::General,
        claim_basis: RecommendationClaimBasis::Observation,
        expected_benefit: Some(
            "Establishes current runtime evidence before another build or repair attempt.".into(),
        ),
        risk: Some(format!(
            "{} remains unverified until the failed stage is rerun successfully.",
            failed_stage.display_name()
        )),
        proposed_action: Some(RecommendationActionIntent {
            tool_id: "eevee.runtime.inspect".into(),
            arguments: json!({}),
            exact_scope: "Current Eevee runtime state only".into(),
            consequence:
                "Reads current runtime state without changing project files or application state."
                    .into(),
        }),
        ranking: RecommendationRankingSignals {
            relevance_basis_points: 10_000,
            expected_benefit_basis_points: 8_000,
            estimated_cost_basis_points: 500,
        },
        created_at_unix_ms: observation.report_updated_at_unix_ms,
        expires_at_unix_ms: observation
            .report_updated_at_unix_ms
            .checked_add(PROJECT_HEALTH_REPORT_MAX_AGE_MS),
    };
    candidate.validate()?;
    Ok(candidate)
}

fn is_lowercase_sha256(value: &str) -> bool {
    value.len() == SHA256_HEX_LENGTH
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

#[cfg(test)]
mod tests {
    use super::*;
    use eevee_actions::{EvidenceReference, EvidenceSource};
    use serde_json::json;

    const NOW: u64 = 2_000_000_000;
    const REPORT_TIME: u64 = NOW - 1_000;
    const DIGEST_A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const DIGEST_B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

    fn failed_observation() -> ProjectHealthObservationAdapterInput {
        ProjectHealthObservationAdapterInput {
            schema_version: PROJECT_HEALTH_SCHEMA_VERSION,
            status: ProjectHealthReportStatus::Failed,
            failed_stage: Some(ProjectHealthStage::RustTests),
            report_sha256: DIGEST_A.into(),
            report_updated_at_unix_ms: REPORT_TIME,
            report_completed_at_unix_ms: Some(REPORT_TIME),
            verified_at_unix_ms: REPORT_TIME + 1,
            verification: EvidenceVerdict::Verified,
        }
    }

    fn candidate(
        outcome: ProjectHealthRecommendationOutcome,
    ) -> eevee_actions::RecommendationCandidate {
        match outcome {
            ProjectHealthRecommendationOutcome::Candidate { candidate } => *candidate,
            other => panic!("expected candidate, got {other:?}"),
        }
    }

    #[test]
    fn verified_fresh_failure_produces_one_direct_evidence_backed_candidate() {
        let outcome = generate_project_health_recommendation(&failed_observation(), NOW);
        assert_eq!(outcome.material_fingerprint(), format!("sha256:{DIGEST_A}"));
        let candidate = candidate(outcome);

        candidate.validate().unwrap();
        assert_eq!(candidate.evidence.len(), 1);
        assert_eq!(candidate.subject_key, "project.health.rust_tests");
        assert!(candidate.title.contains("Rust tests"));
        assert!(candidate.summary.contains("rust_tests as failed"));
        assert_eq!(candidate.evidence[0].basis, EvidenceBasis::Direct);
        assert_eq!(candidate.evidence[0].verdict, EvidenceVerdict::Verified);
        assert_eq!(
            candidate.evidence[0].material_fingerprint,
            format!("sha256:{DIGEST_A}")
        );
        assert!(matches!(
            &candidate.evidence[0].source,
            EvidenceSource::Test { suite, .. } if suite == "eevee-project-health"
        ));
        assert!(matches!(
            &candidate.evidence[0].references[..],
            [EvidenceReference::Artifact {
                locator,
                digest: Some(digest)
            }] if locator == PROJECT_HEALTH_ARTIFACT && digest == &format!("sha256:{DIGEST_A}")
        ));
        let action = candidate.proposed_action.as_ref().unwrap();
        assert_eq!(action.tool_id, "eevee.runtime.inspect");
        assert_eq!(action.arguments, json!({}));
    }

    #[test]
    fn insufficient_project_health_state_has_a_stable_material_fingerprint() {
        let outcome = ProjectHealthRecommendationOutcome::InsufficientData {
            reason: ProjectHealthInsufficientDataReason::ReportIncomplete,
        };
        assert_eq!(
            outcome.material_fingerprint(),
            "project-health:insufficient:report_incomplete"
        );
    }

    #[test]
    fn verified_healthy_report_returns_explicit_no_meaningful_recommendation() {
        let mut observation = failed_observation();
        observation.status = ProjectHealthReportStatus::Passed;
        observation.failed_stage = None;

        assert_eq!(
            generate_project_health_recommendation(&observation, NOW),
            ProjectHealthRecommendationOutcome::NoMeaningfulRecommendation {
                report_sha256: DIGEST_A.into()
            }
        );
    }

    #[test]
    fn running_report_is_insufficient_instead_of_inventing_advice() {
        let mut observation = failed_observation();
        observation.status = ProjectHealthReportStatus::Running;
        observation.failed_stage = None;
        observation.report_completed_at_unix_ms = None;

        assert_eq!(
            generate_project_health_recommendation(&observation, NOW),
            insufficient(ProjectHealthInsufficientDataReason::ReportIncomplete)
        );
    }

    #[test]
    fn stale_and_unverified_reports_are_insufficient() {
        let mut stale = failed_observation();
        stale.report_updated_at_unix_ms = NOW - PROJECT_HEALTH_REPORT_MAX_AGE_MS;
        stale.report_completed_at_unix_ms = Some(stale.report_updated_at_unix_ms);
        stale.verified_at_unix_ms = stale.report_updated_at_unix_ms;
        assert_eq!(
            generate_project_health_recommendation(&stale, NOW),
            insufficient(ProjectHealthInsufficientDataReason::StaleReport)
        );

        for verdict in [EvidenceVerdict::Unverified, EvidenceVerdict::Rejected] {
            let mut observation = failed_observation();
            observation.verification = verdict;
            assert_eq!(
                generate_project_health_recommendation(&observation, NOW),
                insufficient(ProjectHealthInsufficientDataReason::EvidenceNotVerified)
            );
        }
    }

    #[test]
    fn malformed_observations_are_insufficient() {
        let mut invalid_schema = failed_observation();
        invalid_schema.schema_version += 1;
        assert_eq!(
            generate_project_health_recommendation(&invalid_schema, NOW),
            insufficient(ProjectHealthInsufficientDataReason::UnsupportedSchema)
        );

        let mut invalid_digest = failed_observation();
        invalid_digest.report_sha256 = "not-a-digest".into();
        assert_eq!(
            generate_project_health_recommendation(&invalid_digest, NOW),
            insufficient(ProjectHealthInsufficientDataReason::InvalidDigest)
        );

        let mut invalid_time = failed_observation();
        invalid_time.verified_at_unix_ms = NOW + 1;
        assert_eq!(
            generate_project_health_recommendation(&invalid_time, NOW),
            insufficient(ProjectHealthInsufficientDataReason::InvalidTimestamps)
        );

        let mut contradictory = failed_observation();
        contradictory.failed_stage = None;
        assert_eq!(
            generate_project_health_recommendation(&contradictory, NOW),
            insufficient(ProjectHealthInsufficientDataReason::ContradictoryStatus)
        );
    }

    #[test]
    fn identical_observation_has_stable_candidate_and_identities() {
        let observation = failed_observation();
        let first = candidate(generate_project_health_recommendation(&observation, NOW));
        let second = candidate(generate_project_health_recommendation(&observation, NOW));

        assert_eq!(first, second);
        assert_eq!(
            first.semantic_identity().unwrap(),
            second.semantic_identity().unwrap()
        );
        assert_eq!(
            first.material_identity().unwrap(),
            second.material_identity().unwrap()
        );
    }

    #[test]
    fn changed_report_digest_changes_material_but_not_semantic_identity() {
        let first = candidate(generate_project_health_recommendation(
            &failed_observation(),
            NOW,
        ));
        let mut changed = failed_observation();
        changed.report_sha256 = DIGEST_B.into();
        let second = candidate(generate_project_health_recommendation(&changed, NOW));

        assert_eq!(
            first.semantic_identity().unwrap(),
            second.semantic_identity().unwrap()
        );
        assert_ne!(first.id, second.id);
        assert_ne!(
            first.material_identity().unwrap(),
            second.material_identity().unwrap()
        );
    }

    #[test]
    fn adapter_rejects_raw_logs_secrets_and_unknown_fields() {
        let value = json!({
            "schema_version": 1,
            "status": "failed",
            "failed_stage": "rust_tests",
            "report_sha256": DIGEST_A,
            "report_updated_at_unix_ms": REPORT_TIME,
            "report_completed_at_unix_ms": REPORT_TIME,
            "verified_at_unix_ms": REPORT_TIME + 1,
            "verification": "verified",
            "raw_log": "panic backtrace with sk-live-secret"
        });
        assert!(serde_json::from_value::<ProjectHealthObservationAdapterInput>(value).is_err());

        let mut malicious_digest = failed_observation();
        malicious_digest.report_sha256 = "sk-live-secret and raw log".into();
        let outcome = generate_project_health_recommendation(&malicious_digest, NOW);
        let encoded = serde_json::to_string(&outcome).unwrap();
        assert!(!encoded.contains("sk-live-secret"));
        assert!(!encoded.contains("raw log"));

        let candidate = candidate(generate_project_health_recommendation(
            &failed_observation(),
            NOW,
        ));
        let encoded = serde_json::to_string(&candidate).unwrap();
        assert!(!encoded.contains("panic"));
        assert!(!encoded.contains("backtrace"));
        assert!(!encoded.contains("secret"));
    }
}
