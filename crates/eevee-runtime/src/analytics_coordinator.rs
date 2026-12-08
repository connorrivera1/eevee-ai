use eevee_actions::{
    AnalyticsEvaluation, AnalyticsEvaluationId, AnalyticsEvaluationOutcome, AnalyticsProvider,
    AnalyticsQuery, AnalyticsSnapshot, AnomalyMethod, AnomalyThreshold, CausationAssessment,
    RecommendationCandidate, SourceAvailability,
};
use eevee_events::{
    AuditEvent, CorrelationId, DomainEvent, EventEnvelope, EventPayload, ProjectionEvent,
};

use super::{
    AnalyticsService, EeveeRuntime, LocalApplicationAnalyticsInput, LocalAuditAggregate,
    LocalProjectHealthSignal, YouTubeAnalyticsFixture, YouTubeAnalyticsRequest, now_unix_ms,
};
use serde::Serialize;

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct AnalyticsSourceUiSummary {
    pub source_id: String,
    pub provider: String,
    pub description: String,
    pub availability: String,
    pub availability_detail: String,
    pub expected_lag_ms: u64,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct AnalyticsSnapshotUiSummary {
    pub snapshot_id: String,
    pub source_id: String,
    pub metric_id: String,
    pub metric_name: String,
    pub unit: String,
    pub window_start_unix_ms: u64,
    pub window_end_unix_ms: u64,
    pub value: Option<String>,
    pub sample_size: Option<u64>,
    pub availability: String,
    pub availability_detail: String,
    pub confidence_basis_points: u16,
    pub receipt_verified: bool,
    pub fixture: bool,
    pub captured_at_unix_ms: u64,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct AnalyticsEvaluationUiSummary {
    pub evaluation_id: String,
    pub metric_id: String,
    pub outcome: String,
    pub outcome_detail: String,
    pub classification: Option<String>,
    pub current_value: Option<String>,
    pub baseline_value: Option<String>,
    pub relative_delta_basis_points: Option<i64>,
    pub confidence_basis_points: Option<u16>,
    pub causation: String,
    pub evaluated_at_unix_ms: u64,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize)]
pub struct AnalyticsUiSummary {
    pub sources: Vec<AnalyticsSourceUiSummary>,
    pub snapshots: Vec<AnalyticsSnapshotUiSummary>,
    pub evaluations: Vec<AnalyticsEvaluationUiSummary>,
}

impl EeveeRuntime {
    pub fn analytics_service(&self) -> &AnalyticsService {
        &self.analytics
    }

    pub fn analytics_ui_summary(&self) -> AnalyticsUiSummary {
        let sources = self
            .analytics
            .sources()
            .map(|source| {
                let (availability, availability_detail) =
                    source_availability_ui(&source.availability);
                AnalyticsSourceUiSummary {
                    source_id: source.id.to_string(),
                    provider: provider_label(source.provider).into(),
                    description: source.description.clone(),
                    availability: availability.into(),
                    availability_detail,
                    expected_lag_ms: source.expected_lag_ms,
                }
            })
            .collect();
        let snapshots = self
            .analytics
            .snapshots()
            .iter()
            .rev()
            .take(12)
            .map(|snapshot| {
                let (availability, availability_detail) =
                    analytics_availability_ui(&snapshot.availability);
                AnalyticsSnapshotUiSummary {
                    snapshot_id: snapshot.id.to_string(),
                    source_id: snapshot.query.source_id.to_string(),
                    metric_id: snapshot.query.metric.id.to_string(),
                    metric_name: snapshot.query.metric.name.clone(),
                    unit: snapshot.query.metric.unit.label().into(),
                    window_start_unix_ms: snapshot.query.window.start_unix_ms,
                    window_end_unix_ms: snapshot.query.window.end_unix_ms,
                    value: snapshot
                        .observation
                        .as_ref()
                        .map(|observation| observation.value.display()),
                    sample_size: snapshot
                        .observation
                        .as_ref()
                        .map(|observation| observation.sample_size),
                    availability: availability.into(),
                    availability_detail,
                    confidence_basis_points: snapshot.confidence.basis_points,
                    receipt_verified: snapshot.receipt.as_ref().is_some_and(|receipt| {
                        receipt.query_fingerprint
                            == snapshot.query.fingerprint().unwrap_or_default()
                    }),
                    fixture: snapshot
                        .receipt
                        .as_ref()
                        .is_some_and(|receipt| receipt.fixture),
                    captured_at_unix_ms: snapshot.captured_at_unix_ms,
                }
            })
            .collect();
        let evaluations = self
            .analytics
            .evaluations()
            .iter()
            .rev()
            .take(12)
            .map(|evaluation| {
                let (outcome, outcome_detail) = evaluation_outcome_ui(&evaluation.outcome);
                let anomaly = evaluation.anomaly.as_ref();
                AnalyticsEvaluationUiSummary {
                    evaluation_id: evaluation.id.to_string(),
                    metric_id: evaluation.query.metric.id.to_string(),
                    outcome: outcome.into(),
                    outcome_detail,
                    classification: anomaly
                        .map(|anomaly| anomaly_classification_ui(anomaly.classification).into()),
                    current_value: anomaly.map(|anomaly| anomaly.current.display()),
                    baseline_value: anomaly.map(|anomaly| anomaly.baseline.display()),
                    relative_delta_basis_points: anomaly
                        .and_then(|anomaly| anomaly.relative_delta_basis_points),
                    confidence_basis_points: anomaly.map(|anomaly| anomaly.confidence.basis_points),
                    causation: anomaly
                        .map(|anomaly| causation_ui(&anomaly.causation))
                        .unwrap_or("unverified".into()),
                    evaluated_at_unix_ms: evaluation.evaluated_at_unix_ms,
                }
            })
            .collect();
        AnalyticsUiSummary {
            sources,
            snapshots,
            evaluations,
        }
    }

    pub fn evaluate_local_analytics(
        &mut self,
        query: AnalyticsQuery,
        audit: LocalAuditAggregate,
        project_health: Option<LocalProjectHealthSignal>,
        threshold: AnomalyThreshold,
        expected_revision: u64,
    ) -> Result<(AnalyticsSnapshot, AnalyticsEvaluation), String> {
        self.evaluate_local_analytics_at(
            query,
            audit,
            project_health,
            threshold,
            expected_revision,
            now_unix_ms(),
        )
    }

    pub fn evaluate_local_analytics_at(
        &mut self,
        query: AnalyticsQuery,
        audit: LocalAuditAggregate,
        project_health: Option<LocalProjectHealthSignal>,
        threshold: AnomalyThreshold,
        expected_revision: u64,
        now: u64,
    ) -> Result<(AnalyticsSnapshot, AnalyticsEvaluation), String> {
        self.require_analytics_snapshot_revision(expected_revision)?;
        let sessions = self.session_manager.persistable_sessions();
        let goals = self.goal_execution.clone();
        let snapshot = self.analytics.capture_local_application(
            query,
            LocalApplicationAnalyticsInput {
                sessions: &sessions,
                goals: &goals,
                audit,
                project_health,
            },
            now,
        )?;
        let evaluation = self
            .analytics
            .evaluate_snapshot(&snapshot.id, threshold, now)?;
        self.record_analytics_result(&snapshot, &evaluation);
        Ok((snapshot, evaluation))
    }

    pub fn evaluate_youtube_analytics_fixture(
        &mut self,
        request: YouTubeAnalyticsRequest,
        credentials_available: bool,
        fixture: Option<YouTubeAnalyticsFixture>,
        threshold: AnomalyThreshold,
        expected_revision: u64,
    ) -> Result<(AnalyticsSnapshot, AnalyticsEvaluation), String> {
        self.evaluate_youtube_analytics_fixture_at(
            request,
            credentials_available,
            fixture,
            threshold,
            expected_revision,
            now_unix_ms(),
        )
    }

    pub fn evaluate_youtube_analytics_fixture_at(
        &mut self,
        request: YouTubeAnalyticsRequest,
        credentials_available: bool,
        fixture: Option<YouTubeAnalyticsFixture>,
        threshold: AnomalyThreshold,
        expected_revision: u64,
        now: u64,
    ) -> Result<(AnalyticsSnapshot, AnalyticsEvaluation), String> {
        self.require_analytics_snapshot_revision(expected_revision)?;
        let snapshot =
            self.analytics
                .capture_youtube(request, credentials_available, fixture, now)?;
        let evaluation = self
            .analytics
            .evaluate_snapshot(&snapshot.id, threshold, now)?;
        self.record_analytics_result(&snapshot, &evaluation);
        Ok((snapshot, evaluation))
    }

    pub fn analytics_recommendation_candidate(
        &mut self,
        evaluation_id: &AnalyticsEvaluationId,
        expected_revision: u64,
    ) -> Result<Option<RecommendationCandidate>, String> {
        self.analytics_recommendation_candidate_at(evaluation_id, expected_revision, now_unix_ms())
    }

    pub fn analytics_recommendation_candidate_at(
        &mut self,
        evaluation_id: &AnalyticsEvaluationId,
        expected_revision: u64,
        now: u64,
    ) -> Result<Option<RecommendationCandidate>, String> {
        self.require_analytics_snapshot_revision(expected_revision)?;
        let candidate = self
            .analytics
            .recommendation_candidate(evaluation_id, now)?;
        if let Some(candidate) = &candidate {
            let evaluation = self
                .analytics
                .evaluations()
                .iter()
                .find(|evaluation| &evaluation.id == evaluation_id)
                .expect("recommendation conversion found its evaluation");
            let method = evaluation
                .anomaly
                .as_ref()
                .map(|anomaly| anomaly_method_label(anomaly.method))
                .unwrap_or("none");
            self.record(EventEnvelope::new(
                EventPayload::Audit(AuditEvent::AnalyticsAnomalyBound {
                    evaluation_id: evaluation_id.to_string(),
                    recommendation_id: candidate.id.to_string(),
                    method: method.into(),
                }),
                "eevee-runtime",
                "eevee-analytics",
                CorrelationId::new(format!("analytics-recommendation-{evaluation_id}")),
            ));
        }
        Ok(candidate)
    }

    fn require_analytics_snapshot_revision(&self, expected_revision: u64) -> Result<(), String> {
        if self.snapshot_revision == expected_revision {
            Ok(())
        } else {
            Err(format!(
                "Analytics state changed: expected snapshot revision {expected_revision}, current revision is {}",
                self.snapshot_revision
            ))
        }
    }

    fn record_analytics_result(
        &mut self,
        snapshot: &AnalyticsSnapshot,
        evaluation: &AnalyticsEvaluation,
    ) {
        let correlation_id = CorrelationId::new(evaluation.id.to_string());
        let material_anomaly = evaluation
            .anomaly
            .as_ref()
            .is_some_and(|anomaly| anomaly.is_material());
        self.latest_event_summary = format!(
            "Analytics evaluation recorded {}",
            evaluation_outcome_label(&evaluation.outcome)
        );
        self.record(EventEnvelope::new(
            EventPayload::Domain(DomainEvent::AnalyticsSnapshotRecorded {
                snapshot_id: snapshot.id.to_string(),
                source_id: snapshot.query.source_id.to_string(),
                availability: availability_label(&snapshot.availability).into(),
            }),
            "eevee-runtime",
            "eevee-analytics",
            correlation_id.clone(),
        ));
        if let Some(receipt) = &snapshot.receipt {
            self.record(EventEnvelope::new(
                EventPayload::Audit(AuditEvent::AnalyticsProviderReceiptRecorded {
                    receipt_id: receipt.id.to_string(),
                    provider: provider_label(receipt.provider).into(),
                    query_fingerprint: receipt.query_fingerprint.clone(),
                    response_digest: receipt.response_digest.clone(),
                    fixture: receipt.fixture,
                }),
                "eevee-runtime",
                "eevee-analytics",
                correlation_id.clone(),
            ));
        }
        self.record(EventEnvelope::new(
            EventPayload::Domain(DomainEvent::AnalyticsEvaluationCompleted {
                evaluation_id: evaluation.id.to_string(),
                outcome: evaluation_outcome_label(&evaluation.outcome).into(),
                material_anomaly,
            }),
            "eevee-runtime",
            "eevee-analytics",
            correlation_id.clone(),
        ));
        self.record(EventEnvelope::new(
            EventPayload::Projection(ProjectionEvent::MissionControlUpdated),
            "eevee-runtime",
            "eevee-analytics",
            correlation_id,
        ));
    }
}

fn source_availability_ui(availability: &SourceAvailability) -> (&'static str, String) {
    match availability {
        SourceAvailability::Available => ("available", "Authorized source is available.".into()),
        SourceAvailability::MissingCredentials { credential } => (
            "missing_credentials",
            format!("Missing required credential: {credential}."),
        ),
        SourceAvailability::Unavailable { reason } => ("unavailable", reason.clone()),
        SourceAvailability::Disabled { reason } => ("disabled", reason.clone()),
    }
}

fn analytics_availability_ui(
    availability: &eevee_actions::AnalyticsAvailability,
) -> (&'static str, String) {
    use eevee_actions::AnalyticsAvailability as A;
    match availability {
        A::Available => ("available", "Exact query returned verified data.".into()),
        A::MissingCredentials { credential } => (
            "missing_credentials",
            format!("Missing required credential: {credential}."),
        ),
        A::ProviderUnavailable { reason } => ("provider_unavailable", reason.clone()),
        A::MissingData { reason } => ("missing_data", reason.clone()),
        A::Lagging {
            data_through_unix_ms,
            required_through_unix_ms,
            ..
        } => (
            "lagging",
            format!(
                "Data covers through {data_through_unix_ms}, below required {required_through_unix_ms}."
            ),
        ),
        A::InsufficientSamples { observed, required } => (
            "insufficient_samples",
            format!("Observed {observed} samples; {required} required."),
        ),
        A::InvalidReceipt { reason } => ("invalid_receipt", reason.clone()),
    }
}

fn evaluation_outcome_ui(outcome: &AnalyticsEvaluationOutcome) -> (&'static str, String) {
    match outcome {
        AnalyticsEvaluationOutcome::AnomalyDetected => (
            "anomaly_detected",
            "A material metric change was verified against its recorded baseline.".into(),
        ),
        AnalyticsEvaluationOutcome::WithinExpectedNoise => (
            "within_expected_noise",
            "The observed change remains within the configured noise threshold.".into(),
        ),
        AnalyticsEvaluationOutcome::InsufficientData { reason } => {
            ("insufficient_data", reason.clone())
        }
        AnalyticsEvaluationOutcome::SourceUnavailable { reason } => {
            ("source_unavailable", reason.clone())
        }
        AnalyticsEvaluationOutcome::DataLagging { reason } => ("data_lagging", reason.clone()),
    }
}

fn causation_ui(causation: &CausationAssessment) -> String {
    match causation {
        CausationAssessment::Observation => "observation_only".into(),
        CausationAssessment::CorrelationOnly => "correlation_only".into(),
        CausationAssessment::Causal {
            method,
            method_verified: true,
        } => format!("verified_causal:{method}"),
        CausationAssessment::Causal {
            method,
            method_verified: false,
        } => format!("unverified_causal:{method}"),
    }
}

fn anomaly_classification_ui(classification: eevee_actions::AnomalyClassification) -> &'static str {
    use eevee_actions::AnomalyClassification as A;
    match classification {
        A::WithinExpectedNoise => "within_expected_noise",
        A::Improvement => "improvement",
        A::Regression => "regression",
        A::Spike => "spike",
        A::Drop => "drop",
    }
}

fn provider_label(provider: AnalyticsProvider) -> &'static str {
    match provider {
        AnalyticsProvider::LocalApplication => "local_application",
        AnalyticsProvider::YoutubeAnalytics => "youtube_analytics",
        AnalyticsProvider::Fixture => "fixture",
    }
}

fn availability_label(availability: &eevee_actions::AnalyticsAvailability) -> &'static str {
    use eevee_actions::AnalyticsAvailability as A;
    match availability {
        A::Available => "available",
        A::MissingCredentials { .. } => "missing_credentials",
        A::ProviderUnavailable { .. } => "provider_unavailable",
        A::MissingData { .. } => "missing_data",
        A::Lagging { .. } => "lagging",
        A::InsufficientSamples { .. } => "insufficient_samples",
        A::InvalidReceipt { .. } => "invalid_receipt",
    }
}

fn evaluation_outcome_label(outcome: &AnalyticsEvaluationOutcome) -> &'static str {
    match outcome {
        AnalyticsEvaluationOutcome::AnomalyDetected => "anomaly_detected",
        AnalyticsEvaluationOutcome::WithinExpectedNoise => "within_expected_noise",
        AnalyticsEvaluationOutcome::InsufficientData { .. } => "insufficient_data",
        AnalyticsEvaluationOutcome::SourceUnavailable { .. } => "source_unavailable",
        AnalyticsEvaluationOutcome::DataLagging { .. } => "data_lagging",
    }
}

fn anomaly_method_label(method: AnomalyMethod) -> &'static str {
    match method {
        AnomalyMethod::RelativeDelta => "relative_delta",
        AnomalyMethod::RobustMedianAbsoluteDeviation => "robust_median_absolute_deviation",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eevee_actions::{
        ANALYTICS_SCHEMA_VERSION, AnalyticsQueryId, AnalyticsSourceId, BaselineStrategy,
        ExactTimeWindow, MetricAggregation, MetricDefinition, MetricDirection, MetricId,
        MetricObservation, MetricUnit, MetricValue,
    };
    use std::collections::BTreeMap;

    fn youtube_query(id: &str, start: u64, end: u64) -> AnalyticsQuery {
        AnalyticsQuery {
            schema_version: ANALYTICS_SCHEMA_VERSION,
            id: AnalyticsQueryId::new(id).unwrap(),
            source_id: AnalyticsSourceId::new("eevee.youtube-analytics").unwrap(),
            metric: MetricDefinition {
                id: MetricId::new("views").unwrap(),
                name: "Video views".into(),
                unit: MetricUnit::Count,
                aggregation: MetricAggregation::Sum,
                direction: MetricDirection::HigherIsBetter,
            },
            dimensions: BTreeMap::from([("video".into(), "video-1".into())]),
            window: ExactTimeWindow::new(start, end).unwrap(),
            baseline: BaselineStrategy::AlignedPreviousWindow,
            minimum_sample_size: 10,
            issued_at_unix_ms: end + 1,
        }
    }

    fn fixture(query: &AnalyticsQuery, value: i64) -> YouTubeAnalyticsFixture {
        YouTubeAnalyticsFixture {
            query_fingerprint: query.fingerprint().unwrap(),
            provider_request_id: format!("request-{}", query.id),
            response_digest: format!("sha256-{}", query.id),
            data_through_unix_ms: query.window.end_unix_ms,
            observation: MetricObservation {
                value: MetricValue::integer(value),
                sample_size: 20,
                missing_samples: 0,
            },
        }
    }

    fn threshold() -> AnomalyThreshold {
        AnomalyThreshold {
            relative_delta_basis_points: 2_000,
            robust_z_milli: 3_500,
            noise_floor_scaled: 5,
            minimum_sample_size: 10,
        }
    }

    #[test]
    fn runtime_records_exact_provider_receipts_and_metadata_only_events() {
        let mut runtime = EeveeRuntime::start();
        let previous = youtube_query("previous", 1_000, 2_000);
        let revision = runtime.snapshot().snapshot_revision;
        runtime
            .evaluate_youtube_analytics_fixture_at(
                YouTubeAnalyticsRequest {
                    query: previous.clone(),
                    credential_reference: "youtube-oauth".into(),
                },
                true,
                Some(fixture(&previous, 100)),
                threshold(),
                revision,
                2_100,
            )
            .unwrap();

        assert_eq!(runtime.analytics_service().receipts().len(), 1);
        assert!(
            runtime
                .events_by_class(eevee_events::EventClass::Audit)
                .iter()
                .any(|event| matches!(
                    event.payload,
                    EventPayload::Audit(AuditEvent::AnalyticsProviderReceiptRecorded { .. })
                ))
        );
    }

    #[test]
    fn stale_revision_cannot_mutate_analytics() {
        let mut runtime = EeveeRuntime::start();
        let revision = runtime.snapshot().snapshot_revision;
        let query = youtube_query("missing", 1_000, 2_000);
        runtime
            .evaluate_youtube_analytics_fixture_at(
                YouTubeAnalyticsRequest {
                    query: query.clone(),
                    credential_reference: "youtube-oauth".into(),
                },
                false,
                None,
                threshold(),
                revision,
                2_100,
            )
            .unwrap();
        let error = runtime
            .evaluate_youtube_analytics_fixture_at(
                YouTubeAnalyticsRequest {
                    query,
                    credential_reference: "youtube-oauth".into(),
                },
                false,
                None,
                threshold(),
                revision,
                2_200,
            )
            .unwrap_err();
        assert!(error.contains("Analytics state changed"));
    }
}
