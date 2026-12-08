use eevee_actions::{
    ANALYTICS_SCHEMA_VERSION, AnalyticsEvaluation, AnalyticsEvaluationId, AnalyticsQuery,
    AnalyticsQueryId, BaselineStrategy, Briefing, BriefingActionEffect, BriefingEvidence,
    BriefingItem, BriefingItemKind, BriefingLocatorKind, BriefingMateriality, BriefingResourceKind,
    BriefingSupportingResource, EvidenceBasis, ExactTimeWindow, MetricAggregation,
    MetricDefinition, MetricDirection, MetricId, MetricUnit,
};
use eevee_runtime::{AnalyticsService, EeveeRuntime, LocalAuditAggregate, YouTubeAnalyticsRequest};
use serde::Serialize;
use std::collections::BTreeMap;

const ANALYTICS_WINDOW_MS: u64 = 24 * 60 * 60 * 1_000;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize)]
pub(crate) struct LocalAnalyticsWindowInput {
    pub domain_event_count: u64,
    pub audit_event_count: u64,
}

impl From<LocalAnalyticsWindowInput> for LocalAuditAggregate {
    fn from(input: LocalAnalyticsWindowInput) -> Self {
        Self {
            domain_event_count: input.domain_event_count,
            audit_event_count: input.audit_event_count,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub(crate) struct AnalyticsRefreshOutcome {
    pub previous_evaluation_id: String,
    pub current_evaluation_id: String,
    pub recommendation_id: Option<String>,
}

pub(crate) fn refresh_local_audit_analytics_at(
    runtime: &mut EeveeRuntime,
    previous: LocalAnalyticsWindowInput,
    current: LocalAnalyticsWindowInput,
    expected_revision: u64,
    now_unix_ms: u64,
) -> Result<AnalyticsRefreshOutcome, String> {
    let current_window_start = now_unix_ms
        .checked_sub(ANALYTICS_WINDOW_MS)
        .ok_or_else(|| "Local analytics current window underflowed Unix time".to_string())?;
    let previous_window_start = current_window_start
        .checked_sub(ANALYTICS_WINDOW_MS)
        .ok_or_else(|| "Local analytics baseline window underflowed Unix time".to_string())?;

    let previous_query = local_audit_query(
        format!("local-audit-previous-{current_window_start}"),
        previous_window_start,
        current_window_start,
        now_unix_ms,
    )?;
    let (_, previous_evaluation) = runtime.evaluate_local_analytics_at(
        previous_query,
        previous.into(),
        None,
        anomaly_threshold(),
        expected_revision,
        now_unix_ms,
    )?;
    let current_revision = runtime.snapshot().snapshot_revision;
    let current_query = local_audit_query(
        format!("local-audit-current-{now_unix_ms}"),
        current_window_start,
        now_unix_ms,
        now_unix_ms,
    )?;
    let (_, current_evaluation) = runtime.evaluate_local_analytics_at(
        current_query,
        current.into(),
        None,
        anomaly_threshold(),
        current_revision,
        now_unix_ms,
    )?;
    let recommendation_candidate = runtime.analytics_recommendation_candidate_at(
        &current_evaluation.id,
        runtime.snapshot().snapshot_revision,
        now_unix_ms,
    )?;
    let recommendation_id = recommendation_candidate
        .as_ref()
        .map(|candidate| candidate.id.to_string());
    runtime.evaluate_recommendation_candidates_at(
        recommendation_candidate.into_iter().collect(),
        runtime.snapshot().snapshot_revision,
        now_unix_ms,
    )?;

    Ok(AnalyticsRefreshOutcome {
        previous_evaluation_id: previous_evaluation.id.to_string(),
        current_evaluation_id: current_evaluation.id.to_string(),
        recommendation_id,
    })
}

pub(crate) fn record_youtube_unavailable_at(
    runtime: &mut EeveeRuntime,
    video_id: &str,
    expected_revision: u64,
    now_unix_ms: u64,
) -> Result<AnalyticsEvaluation, String> {
    validate_youtube_video_id(video_id)?;
    let start = now_unix_ms
        .checked_sub(7 * ANALYTICS_WINDOW_MS)
        .ok_or_else(|| "YouTube analytics window underflowed Unix time".to_string())?;
    let query = AnalyticsQuery {
        schema_version: ANALYTICS_SCHEMA_VERSION,
        id: AnalyticsQueryId::new(format!("youtube-retention-{video_id}-{now_unix_ms}"))?,
        source_id: AnalyticsService::youtube_source_id(),
        metric: MetricDefinition {
            id: MetricId::new("audience-retention")?,
            name: "Audience retention".into(),
            unit: MetricUnit::BasisPoints,
            aggregation: MetricAggregation::Average,
            direction: MetricDirection::HigherIsBetter,
        },
        dimensions: BTreeMap::from([("video_id".into(), video_id.into())]),
        window: ExactTimeWindow::new(start, now_unix_ms)?,
        baseline: BaselineStrategy::AlignedPreviousWindow,
        minimum_sample_size: 1,
        issued_at_unix_ms: now_unix_ms,
    };
    let (_, evaluation) = runtime.evaluate_youtube_analytics_fixture_at(
        YouTubeAnalyticsRequest {
            query,
            credential_reference: "rankforge-youtube-oauth".into(),
        },
        false,
        None,
        anomaly_threshold(),
        expected_revision,
        now_unix_ms,
    )?;
    runtime.evaluate_recommendation_candidates_at(
        Vec::new(),
        runtime.snapshot().snapshot_revision,
        now_unix_ms,
    )?;
    Ok(evaluation)
}

pub(crate) fn analytics_briefing(
    runtime: &EeveeRuntime,
    evaluation_id: &str,
) -> Result<Briefing, String> {
    let evaluation_id = AnalyticsEvaluationId::new(evaluation_id)?;
    let evaluation = runtime
        .analytics_service()
        .evaluations()
        .iter()
        .find(|evaluation| evaluation.id == evaluation_id)
        .ok_or_else(|| format!("Unknown analytics evaluation '{evaluation_id}'"))?;
    let anomaly = evaluation
        .anomaly
        .as_ref()
        .filter(|anomaly| anomaly.is_material())
        .ok_or_else(|| "Analytics briefing requires a verified material anomaly".to_string())?;
    let snapshot_id = evaluation
        .current_snapshot_id
        .as_ref()
        .ok_or_else(|| "Analytics anomaly has no current snapshot".to_string())?;
    let snapshot = runtime
        .analytics_service()
        .snapshots()
        .iter()
        .find(|snapshot| &snapshot.id == snapshot_id)
        .ok_or_else(|| "Analytics anomaly snapshot is no longer retained".to_string())?;
    let receipt = snapshot
        .receipt
        .as_ref()
        .ok_or_else(|| "Analytics anomaly has no verified provider receipt".to_string())?;
    let baseline = evaluation
        .baseline
        .as_ref()
        .ok_or_else(|| "Analytics anomaly has no recorded baseline".to_string())?;
    let baseline_start = baseline
        .exact_windows
        .iter()
        .map(|window| window.start_unix_ms)
        .min()
        .ok_or_else(|| "Analytics baseline has no exact window".to_string())?;
    let baseline_end = baseline
        .exact_windows
        .iter()
        .map(|window| window.end_unix_ms)
        .max()
        .ok_or_else(|| "Analytics baseline has no exact window".to_string())?;
    let video_id = evaluation.query.dimensions.get("video_id");
    let supporting_resource = video_id
        .map(|video_id| youtube_supporting_resource(video_id, anomaly.confidence.basis_points))
        .transpose()?;
    let summary = format!(
        "{} changed from {} in {}-{} to {} in {}-{}. This is a measured correlation and does not establish a cause.",
        evaluation.query.metric.name,
        anomaly.baseline.display(),
        baseline_start,
        baseline_end,
        anomaly.current.display(),
        evaluation.query.window.start_unix_ms,
        evaluation.query.window.end_unix_ms,
    );
    let briefing = Briefing {
        briefing_id: format!("analytics-briefing-{}", evaluation.id),
        title: "Verified analytics briefing".into(),
        created_at_unix_ms: evaluation.evaluated_at_unix_ms,
        items: vec![BriefingItem {
            item_id: format!("analytics-item-{}", evaluation.id),
            kind: BriefingItemKind::Recommendation,
            claim_or_recommendation: format!(
                "Inspect the measured {} change before choosing a response.",
                evaluation.query.metric.name
            ),
            strongest_evidence: BriefingEvidence {
                evidence_id: format!("analytics-evidence-{}", evaluation.id),
                source: format!("analytics receipt {}", receipt.id),
                summary,
                captured_at_unix_ms: snapshot.captured_at_unix_ms,
                basis: EvidenceBasis::Direct,
                confidence_basis_points: anomaly.confidence.basis_points,
                supporting_resource,
            },
        }],
    };
    briefing.validate()?;
    Ok(briefing)
}

fn local_audit_query(
    id: String,
    start_unix_ms: u64,
    end_unix_ms: u64,
    issued_at_unix_ms: u64,
) -> Result<AnalyticsQuery, String> {
    Ok(AnalyticsQuery {
        schema_version: ANALYTICS_SCHEMA_VERSION,
        id: AnalyticsQueryId::new(id)?,
        source_id: AnalyticsService::local_source_id(),
        metric: MetricDefinition {
            id: MetricId::new("audit-events")?,
            name: "Verified audit events".into(),
            unit: MetricUnit::Count,
            aggregation: MetricAggregation::Count,
            direction: MetricDirection::Neutral,
        },
        dimensions: BTreeMap::from([("component".into(), "eevee-runtime".into())]),
        window: ExactTimeWindow::new(start_unix_ms, end_unix_ms)?,
        baseline: BaselineStrategy::AlignedPreviousWindow,
        minimum_sample_size: 1,
        issued_at_unix_ms,
    })
}

fn anomaly_threshold() -> eevee_actions::AnomalyThreshold {
    eevee_actions::AnomalyThreshold {
        relative_delta_basis_points: 5_000,
        robust_z_milli: 3_500,
        noise_floor_scaled: 3,
        minimum_sample_size: 1,
    }
}

fn youtube_supporting_resource(
    video_id: &str,
    confidence_basis_points: u16,
) -> Result<BriefingSupportingResource, String> {
    validate_youtube_video_id(video_id)?;
    let locator = format!(
        "https://studio.youtube.com/video/{video_id}/analytics/tab-engagement/period-default"
    );
    Ok(BriefingSupportingResource {
        resource_id: format!("youtube-retention-{video_id}"),
        application_id: "com.google.Chrome".into(),
        application_name: "Google Chrome".into(),
        resource_kind: BriefingResourceKind::YoutubeVideoAnalytics,
        locator_kind: BriefingLocatorKind::WebUrl,
        exact_scope: locator.clone(),
        locator,
        what_to_notice:
            "Compare the exact audience-retention period and the point where viewers leave.".into(),
        materiality: BriefingMateriality {
            basis_points: confidence_basis_points,
            rationale: "The supporting view corresponds to the exact query-bound video.".into(),
        },
        reuse_existing: true,
        effect: BriefingActionEffect::ReadOnly,
        consequential_action: None,
    })
}

fn validate_youtube_video_id(video_id: &str) -> Result<(), String> {
    if video_id.len() != 11
        || !video_id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
    {
        return Err("YouTube analytics requires one exact canonical video ID".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use eevee_actions::{
        AnalyticsEvaluationOutcome, MetricObservation, MetricValue, RecommendationClaimBasis,
    };
    use eevee_runtime::YouTubeAnalyticsFixture;

    #[test]
    fn local_material_change_produces_metric_cited_correlation_safe_recommendation() {
        let mut runtime = EeveeRuntime::start();
        let revision = runtime.snapshot().snapshot_revision;
        let result = refresh_local_audit_analytics_at(
            &mut runtime,
            LocalAnalyticsWindowInput {
                audit_event_count: 2,
                domain_event_count: 10,
            },
            LocalAnalyticsWindowInput {
                audit_event_count: 20,
                domain_event_count: 20,
            },
            revision,
            400_000_000,
        )
        .unwrap();
        let recommendation_id = result.recommendation_id.unwrap();
        let recommendation = runtime
            .recommendation_service()
            .recommendation(&recommendation_id)
            .unwrap();
        let comparison = recommendation.evidence[0]
            .metric_comparison
            .as_ref()
            .unwrap();
        assert_eq!(comparison.current_value, "20");
        assert_eq!(comparison.baseline_value, "2");
        assert_eq!(
            recommendation.evidence[0].claim_basis,
            RecommendationClaimBasis::Correlation
        );
        assert!(
            recommendation.evidence[0]
                .summary
                .contains("does not establish causation")
        );
    }

    #[test]
    fn missing_youtube_credentials_are_persisted_as_unavailable_without_recommendation() {
        let mut runtime = EeveeRuntime::start();
        let revision = runtime.snapshot().snapshot_revision;
        let evaluation =
            record_youtube_unavailable_at(&mut runtime, "abc123def45", revision, 700_000_000)
                .unwrap();
        assert!(matches!(
            evaluation.outcome,
            AnalyticsEvaluationOutcome::SourceUnavailable { .. }
        ));
        assert!(
            runtime
                .recommendation_service()
                .recommendations()
                .next()
                .is_none()
        );
        assert_eq!(
            runtime.analytics_ui_summary().snapshots[0].availability,
            "missing_credentials"
        );
    }

    #[test]
    fn youtube_fixture_anomaly_builds_exact_guided_evidence_briefing() {
        let mut runtime = EeveeRuntime::start();
        let previous = youtube_query("youtube-prev", 100_000, 200_000);
        let revision = runtime.snapshot().snapshot_revision;
        runtime
            .evaluate_youtube_analytics_fixture_at(
                YouTubeAnalyticsRequest {
                    query: previous.clone(),
                    credential_reference: "fixture".into(),
                },
                true,
                Some(youtube_fixture(&previous, 8_000)),
                anomaly_threshold(),
                revision,
                200_001,
            )
            .unwrap();
        let current = youtube_query("youtube-current", 200_000, 300_000);
        let revision = runtime.snapshot().snapshot_revision;
        let (_, evaluation) = runtime
            .evaluate_youtube_analytics_fixture_at(
                YouTubeAnalyticsRequest {
                    query: current.clone(),
                    credential_reference: "fixture".into(),
                },
                true,
                Some(youtube_fixture(&current, 4_000)),
                anomaly_threshold(),
                revision,
                300_001,
            )
            .unwrap();
        assert_eq!(
            evaluation.outcome,
            AnalyticsEvaluationOutcome::AnomalyDetected
        );
        let briefing = analytics_briefing(&runtime, evaluation.id.as_str()).unwrap();
        let resource = briefing.items[0]
            .strongest_evidence
            .supporting_resource
            .as_ref()
            .unwrap();
        assert_eq!(
            resource.locator,
            "https://studio.youtube.com/video/abc123def45/analytics/tab-engagement/period-default"
        );
        assert!(
            briefing.items[0]
                .strongest_evidence
                .summary
                .contains("does not establish a cause")
        );
    }

    fn youtube_query(id: &str, start: u64, end: u64) -> AnalyticsQuery {
        AnalyticsQuery {
            schema_version: ANALYTICS_SCHEMA_VERSION,
            id: AnalyticsQueryId::new(id).unwrap(),
            source_id: AnalyticsService::youtube_source_id(),
            metric: MetricDefinition {
                id: MetricId::new("audience-retention").unwrap(),
                name: "Audience retention".into(),
                unit: MetricUnit::BasisPoints,
                aggregation: MetricAggregation::Average,
                direction: MetricDirection::HigherIsBetter,
            },
            dimensions: BTreeMap::from([("video_id".into(), "abc123def45".into())]),
            window: ExactTimeWindow::new(start, end).unwrap(),
            baseline: BaselineStrategy::AlignedPreviousWindow,
            minimum_sample_size: 1,
            issued_at_unix_ms: end,
        }
    }

    fn youtube_fixture(query: &AnalyticsQuery, value: i64) -> YouTubeAnalyticsFixture {
        YouTubeAnalyticsFixture {
            query_fingerprint: query.fingerprint().unwrap(),
            provider_request_id: format!("fixture-{}", query.id),
            response_digest: format!("sha256-{}", query.id),
            data_through_unix_ms: query.window.end_unix_ms,
            observation: MetricObservation {
                value: MetricValue::integer(value),
                sample_size: 100,
                missing_samples: 0,
            },
        }
    }
}
