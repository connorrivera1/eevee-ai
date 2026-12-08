use crate::{GoalExecutionService, RuntimeSession};
use eevee_actions::{
    ANALYTICS_SCHEMA_VERSION, AnalyticsAvailability, AnalyticsConfidence, AnalyticsEvaluation,
    AnalyticsEvaluationId, AnalyticsEvaluationOutcome, AnalyticsLag, AnalyticsProvider,
    AnalyticsQuery, AnalyticsReceiptId, AnalyticsSnapshot, AnalyticsSnapshotId, AnalyticsSource,
    AnalyticsSourceId, AnomalyAssessment, AnomalyClassification, AnomalyMethod, AnomalyThreshold,
    BaselineAssessment, BaselineMethod, BaselineStrategy, CausationAssessment, EvidenceBasis,
    EvidenceConfidence, EvidenceId, EvidenceReference, EvidenceSource, EvidenceVerdict, GoalStatus,
    MAX_ANALYTICS_EVALUATIONS, MAX_ANALYTICS_RECEIPTS, MAX_ANALYTICS_SNAPSHOTS, MetricComparison,
    MetricDirection, MetricObservation, MetricUnit, MetricValue, ProviderReceipt,
    RecommendationActionIntent, RecommendationCandidate, RecommendationCategory,
    RecommendationClaimBasis, RecommendationConfidence, RecommendationDomain,
    RecommendationEvidence, RecommendationId, RecommendationRankingSignals, RecommendationUrgency,
    SourceAvailability,
};
use serde::{Deserialize, Serialize};
use std::cmp::Reverse;
use std::collections::BTreeMap;

pub const ANALYTICS_SERVICE_SCHEMA_VERSION: u16 = 1;

const LOCAL_SOURCE_ID: &str = "eevee.local-application";
const YOUTUBE_SOURCE_ID: &str = "eevee.youtube-analytics";

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct LocalAuditAggregate {
    pub domain_event_count: u64,
    pub audit_event_count: u64,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct LocalProjectHealthSignal {
    pub report_id: String,
    pub passed: bool,
    pub verified: bool,
    pub observed_at_unix_ms: u64,
}

pub struct LocalApplicationAnalyticsInput<'a> {
    pub sessions: &'a [RuntimeSession],
    pub goals: &'a GoalExecutionService,
    pub audit: LocalAuditAggregate,
    pub project_health: Option<LocalProjectHealthSignal>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct YouTubeAnalyticsRequest {
    pub query: AnalyticsQuery,
    pub credential_reference: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct YouTubeAnalyticsFixture {
    pub query_fingerprint: String,
    pub provider_request_id: String,
    pub response_digest: String,
    pub data_through_unix_ms: u64,
    pub observation: MetricObservation,
}

impl YouTubeAnalyticsFixture {
    pub fn validate_for(&self, query: &AnalyticsQuery) -> Result<(), String> {
        if self.query_fingerprint != query.fingerprint()? {
            return Err("YouTube fixture is not bound to the exact analytics query".into());
        }
        validate_identifier("YouTube provider request id", &self.provider_request_id)?;
        validate_identifier("YouTube response digest", &self.response_digest)?;
        self.observation.validate()?;
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AnalyticsService {
    schema_version: u16,
    #[serde(default)]
    sources: BTreeMap<AnalyticsSourceId, AnalyticsSource>,
    #[serde(default)]
    receipts: Vec<ProviderReceipt>,
    #[serde(default)]
    snapshots: Vec<AnalyticsSnapshot>,
    #[serde(default)]
    evaluations: Vec<AnalyticsEvaluation>,
    #[serde(default = "default_next_sequence")]
    next_sequence: u64,
}

impl Default for AnalyticsService {
    fn default() -> Self {
        let sources = [
            AnalyticsSource {
                schema_version: ANALYTICS_SCHEMA_VERSION,
                id: AnalyticsSourceId::new(LOCAL_SOURCE_ID)
                    .expect("local source id is static and valid"),
                provider: AnalyticsProvider::LocalApplication,
                provider_version: "v1".into(),
                description: "Durable Eevee runtime, goal, audit, and project-health metrics"
                    .into(),
                availability: SourceAvailability::Available,
                required_credentials: Vec::new(),
                expected_lag_ms: 0,
                registered_at_unix_ms: 1,
            },
            AnalyticsSource {
                schema_version: ANALYTICS_SCHEMA_VERSION,
                id: AnalyticsSourceId::new(YOUTUBE_SOURCE_ID)
                    .expect("YouTube source id is static and valid"),
                provider: AnalyticsProvider::YoutubeAnalytics,
                provider_version: "v2".into(),
                description: "Authorized YouTube Analytics query results".into(),
                availability: SourceAvailability::MissingCredentials {
                    credential: "youtube-analytics-oauth".into(),
                },
                required_credentials: vec!["youtube-analytics-oauth".into()],
                expected_lag_ms: 48 * 60 * 60 * 1_000,
                registered_at_unix_ms: 1,
            },
        ]
        .into_iter()
        .map(|source| (source.id.clone(), source))
        .collect();
        Self {
            schema_version: ANALYTICS_SERVICE_SCHEMA_VERSION,
            sources,
            receipts: Vec::new(),
            snapshots: Vec::new(),
            evaluations: Vec::new(),
            next_sequence: 1,
        }
    }
}

impl AnalyticsService {
    pub fn local_source_id() -> AnalyticsSourceId {
        AnalyticsSourceId::new(LOCAL_SOURCE_ID).expect("local source id is static and valid")
    }

    pub fn youtube_source_id() -> AnalyticsSourceId {
        AnalyticsSourceId::new(YOUTUBE_SOURCE_ID).expect("YouTube source id is static and valid")
    }

    pub fn sources(&self) -> impl Iterator<Item = &AnalyticsSource> {
        self.sources.values()
    }

    pub fn receipts(&self) -> &[ProviderReceipt] {
        &self.receipts
    }

    pub fn snapshots(&self) -> &[AnalyticsSnapshot] {
        &self.snapshots
    }

    pub fn evaluations(&self) -> &[AnalyticsEvaluation] {
        &self.evaluations
    }

    pub fn latest_evaluation(&self) -> Option<&AnalyticsEvaluation> {
        self.evaluations.last()
    }

    pub fn register_source(&mut self, source: AnalyticsSource) -> Result<(), String> {
        source.validate()?;
        if self
            .sources
            .get(&source.id)
            .is_some_and(|existing| existing.provider != source.provider)
            && self
                .snapshots
                .iter()
                .any(|snapshot| snapshot.query.source_id == source.id)
        {
            return Err(
                "Analytics source provider cannot change while retained snapshots reference it"
                    .into(),
            );
        }
        self.sources.insert(source.id.clone(), source);
        Ok(())
    }

    pub fn capture_local_application(
        &mut self,
        query: AnalyticsQuery,
        input: LocalApplicationAnalyticsInput<'_>,
        captured_at_unix_ms: u64,
    ) -> Result<AnalyticsSnapshot, String> {
        query.validate()?;
        if query.source_id != Self::local_source_id() {
            return Err("Local analytics query must target Eevee's local source".into());
        }
        let (value, sample_size, missing_samples) =
            local_metric_value(&query, &input).map_err(|error| {
                format!(
                    "Local metric '{}' could not be evaluated: {error}",
                    query.metric.id
                )
            })?;
        let query_fingerprint = query.fingerprint()?;
        let sequence = self.take_sequence();
        let provider_request_id = format!("local-request-{sequence}");
        let receipt_id = AnalyticsReceiptId::new(format!("local-receipt-{sequence}"))?;
        let snapshot_id = AnalyticsSnapshotId::new(format!("local-snapshot-{sequence}"))?;
        let response_material =
            format!("{query_fingerprint}|{value:?}|{sample_size}|{missing_samples}");
        let receipt = ProviderReceipt {
            schema_version: ANALYTICS_SCHEMA_VERSION,
            id: receipt_id,
            provider: AnalyticsProvider::LocalApplication,
            provider_request_id,
            provider_version: "v1".into(),
            query_fingerprint,
            response_digest: format!("fnv1a-{:016x}", stable_hash(response_material.as_bytes())),
            received_at_unix_ms: captured_at_unix_ms,
            data_through_unix_ms: query.window.end_unix_ms,
            fixture: false,
        };
        let (availability, observation, confidence) = if sample_size < query.minimum_sample_size {
            (
                AnalyticsAvailability::InsufficientSamples {
                    observed: sample_size,
                    required: query.minimum_sample_size,
                },
                None,
                AnalyticsConfidence {
                    basis_points: 0,
                    rationale: "The exact local window did not contain enough samples".into(),
                },
            )
        } else {
            (
                AnalyticsAvailability::Available,
                Some(MetricObservation {
                    value,
                    sample_size,
                    missing_samples,
                }),
                AnalyticsConfidence {
                    basis_points: if missing_samples == 0 { 9_500 } else { 8_000 },
                    rationale: "Computed from durable local application records".into(),
                },
            )
        };
        let snapshot = AnalyticsSnapshot {
            schema_version: ANALYTICS_SCHEMA_VERSION,
            id: snapshot_id,
            query,
            receipt: Some(receipt),
            observation,
            availability,
            lag: AnalyticsLag::Current {
                lag_ms: captured_at_unix_ms.saturating_sub(
                    input
                        .project_health
                        .as_ref()
                        .map_or(captured_at_unix_ms, |signal| signal.observed_at_unix_ms),
                ),
            },
            confidence,
            captured_at_unix_ms,
        };
        self.record_snapshot(snapshot.clone())?;
        Ok(snapshot)
    }

    pub fn capture_youtube(
        &mut self,
        request: YouTubeAnalyticsRequest,
        credentials_available: bool,
        fixture: Option<YouTubeAnalyticsFixture>,
        captured_at_unix_ms: u64,
    ) -> Result<AnalyticsSnapshot, String> {
        request.query.validate()?;
        validate_identifier(
            "YouTube credential reference",
            &request.credential_reference,
        )?;
        if request.query.source_id != Self::youtube_source_id() {
            return Err("YouTube analytics request must target the YouTube source".into());
        }
        let sequence = self.take_sequence();
        let snapshot_id = AnalyticsSnapshotId::new(format!("youtube-snapshot-{sequence}"))?;
        let snapshot = if !credentials_available {
            AnalyticsSnapshot {
                schema_version: ANALYTICS_SCHEMA_VERSION,
                id: snapshot_id,
                query: request.query,
                receipt: None,
                observation: None,
                availability: AnalyticsAvailability::MissingCredentials {
                    credential: request.credential_reference,
                },
                lag: AnalyticsLag::Unknown,
                confidence: AnalyticsConfidence {
                    basis_points: 0,
                    rationale: "YouTube Analytics credentials were not available".into(),
                },
                captured_at_unix_ms,
            }
        } else if let Some(fixture) = fixture {
            fixture.validate_for(&request.query)?;
            let data_lag = request
                .query
                .window
                .end_unix_ms
                .saturating_sub(fixture.data_through_unix_ms);
            let source = self
                .sources
                .get(&Self::youtube_source_id())
                .ok_or_else(|| "YouTube analytics source is not registered".to_string())?;
            let receipt = ProviderReceipt {
                schema_version: ANALYTICS_SCHEMA_VERSION,
                id: AnalyticsReceiptId::new(format!("youtube-receipt-{sequence}"))?,
                provider: AnalyticsProvider::YoutubeAnalytics,
                provider_request_id: fixture.provider_request_id,
                provider_version: source.provider_version.clone(),
                query_fingerprint: fixture.query_fingerprint,
                response_digest: fixture.response_digest,
                received_at_unix_ms: captured_at_unix_ms,
                data_through_unix_ms: fixture.data_through_unix_ms,
                fixture: true,
            };
            let sufficiently_current = data_lag == 0;
            let sufficiently_sampled =
                fixture.observation.sample_size >= request.query.minimum_sample_size;
            let (availability, observation, confidence, lag) = if !sufficiently_current {
                (
                    AnalyticsAvailability::Lagging {
                        data_through_unix_ms: fixture.data_through_unix_ms,
                        required_through_unix_ms: request.query.window.end_unix_ms,
                        allowed_lag_ms: source.expected_lag_ms,
                    },
                    None,
                    AnalyticsConfidence {
                        basis_points: 0,
                        rationale: "Fixture data did not cover the allowed reporting lag".into(),
                    },
                    AnalyticsLag::Delayed {
                        lag_ms: data_lag,
                        allowed_lag_ms: source.expected_lag_ms,
                    },
                )
            } else if !sufficiently_sampled {
                (
                    AnalyticsAvailability::InsufficientSamples {
                        observed: fixture.observation.sample_size,
                        required: request.query.minimum_sample_size,
                    },
                    None,
                    AnalyticsConfidence {
                        basis_points: 0,
                        rationale: "Fixture did not contain enough provider samples".into(),
                    },
                    AnalyticsLag::Current { lag_ms: data_lag },
                )
            } else {
                (
                    AnalyticsAvailability::Available,
                    Some(fixture.observation),
                    AnalyticsConfidence {
                        basis_points: 9_000,
                        rationale: "Exact fixture response with a query-bound provider receipt"
                            .into(),
                    },
                    AnalyticsLag::Current { lag_ms: data_lag },
                )
            };
            AnalyticsSnapshot {
                schema_version: ANALYTICS_SCHEMA_VERSION,
                id: snapshot_id,
                query: request.query,
                receipt: Some(receipt),
                observation,
                availability,
                lag,
                confidence,
                captured_at_unix_ms,
            }
        } else {
            AnalyticsSnapshot {
                schema_version: ANALYTICS_SCHEMA_VERSION,
                id: snapshot_id,
                query: request.query,
                receipt: None,
                observation: None,
                availability: AnalyticsAvailability::ProviderUnavailable {
                    reason: "No live YouTube provider adapter or explicit fixture was supplied"
                        .into(),
                },
                lag: AnalyticsLag::Unknown,
                confidence: AnalyticsConfidence {
                    basis_points: 0,
                    rationale: "No provider response was observed".into(),
                },
                captured_at_unix_ms,
            }
        };
        self.record_snapshot(snapshot.clone())?;
        Ok(snapshot)
    }

    pub fn record_snapshot(&mut self, snapshot: AnalyticsSnapshot) -> Result<(), String> {
        snapshot.validate()?;
        let source = self.sources.get(&snapshot.query.source_id).ok_or_else(|| {
            format!(
                "Analytics source '{}' is not registered",
                snapshot.query.source_id
            )
        })?;
        if let Some(receipt) = &snapshot.receipt
            && receipt.provider != source.provider
        {
            return Err("Provider receipt does not match the registered source".into());
        }
        if self
            .snapshots
            .iter()
            .any(|existing| existing.id == snapshot.id)
        {
            return Err(format!(
                "Analytics snapshot '{}' already exists",
                snapshot.id
            ));
        }
        if let Some(receipt) = snapshot.receipt.clone() {
            if self
                .receipts
                .iter()
                .any(|existing| existing.id == receipt.id)
            {
                return Err(format!("Analytics receipt '{}' already exists", receipt.id));
            }
            self.receipts.push(receipt);
            trim_front(&mut self.receipts, MAX_ANALYTICS_RECEIPTS);
        }
        self.snapshots.push(snapshot);
        trim_front(&mut self.snapshots, MAX_ANALYTICS_SNAPSHOTS);
        self.evaluations.retain(|evaluation| {
            evaluation
                .current_snapshot_id
                .as_ref()
                .is_none_or(|snapshot_id| {
                    self.snapshots
                        .iter()
                        .any(|snapshot| &snapshot.id == snapshot_id)
                })
        });
        Ok(())
    }

    pub fn evaluate_snapshot(
        &mut self,
        snapshot_id: &AnalyticsSnapshotId,
        threshold: AnomalyThreshold,
        evaluated_at_unix_ms: u64,
    ) -> Result<AnalyticsEvaluation, String> {
        threshold.validate()?;
        let snapshot = self
            .snapshots
            .iter()
            .find(|snapshot| &snapshot.id == snapshot_id)
            .cloned()
            .ok_or_else(|| format!("Analytics snapshot '{snapshot_id}' was not found"))?;
        let evaluation_id =
            AnalyticsEvaluationId::new(format!("analytics-evaluation-{}", self.take_sequence()))?;
        let mut evaluation = AnalyticsEvaluation {
            schema_version: ANALYTICS_SCHEMA_VERSION,
            id: evaluation_id,
            query: snapshot.query.clone(),
            current_snapshot_id: Some(snapshot.id.clone()),
            baseline: None,
            anomaly: None,
            outcome: AnalyticsEvaluationOutcome::InsufficientData {
                reason: "Evaluation has not run".into(),
            },
            evaluated_at_unix_ms,
        };
        if !snapshot.availability.is_available() {
            evaluation.outcome = availability_outcome(&snapshot.availability);
            return self.finish_evaluation(evaluation);
        }
        let current = snapshot
            .observation
            .as_ref()
            .ok_or_else(|| "Available analytics snapshot lost its observation".to_string())?;
        if current.sample_size < threshold.minimum_sample_size {
            evaluation.outcome = AnalyticsEvaluationOutcome::InsufficientData {
                reason: format!(
                    "Current window has {} samples; {} are required",
                    current.sample_size, threshold.minimum_sample_size
                ),
            };
            return self.finish_evaluation(evaluation);
        }
        let baseline = match self.baseline_for(&snapshot, evaluated_at_unix_ms)? {
            Some(baseline) => baseline,
            None => {
                evaluation.outcome = AnalyticsEvaluationOutcome::InsufficientData {
                    reason: "No complete, aligned comparable baseline was available".into(),
                };
                return self.finish_evaluation(evaluation);
            }
        };
        if baseline.sample_size < threshold.minimum_sample_size {
            evaluation.baseline = Some(baseline.clone());
            evaluation.outcome = AnalyticsEvaluationOutcome::InsufficientData {
                reason: format!(
                    "Baseline has {} samples; {} are required",
                    baseline.sample_size, threshold.minimum_sample_size
                ),
            };
            return self.finish_evaluation(evaluation);
        }
        if current.value.scale_power != baseline.value.scale_power {
            evaluation.baseline = Some(baseline);
            evaluation.outcome = AnalyticsEvaluationOutcome::InsufficientData {
                reason: "Current and baseline values use incompatible scales".into(),
            };
            return self.finish_evaluation(evaluation);
        }
        let anomaly = assess_anomaly(
            current,
            &baseline,
            snapshot.query.metric.direction,
            threshold,
        );
        evaluation.baseline = Some(baseline);
        evaluation.outcome = if anomaly.is_material() {
            AnalyticsEvaluationOutcome::AnomalyDetected
        } else {
            AnalyticsEvaluationOutcome::WithinExpectedNoise
        };
        evaluation.anomaly = Some(anomaly);
        self.finish_evaluation(evaluation)
    }

    pub fn recommendation_candidate(
        &self,
        evaluation_id: &AnalyticsEvaluationId,
        created_at_unix_ms: u64,
    ) -> Result<Option<RecommendationCandidate>, String> {
        let evaluation = self
            .evaluations
            .iter()
            .find(|evaluation| &evaluation.id == evaluation_id)
            .ok_or_else(|| format!("Analytics evaluation '{evaluation_id}' was not found"))?;
        let Some(anomaly) = evaluation
            .anomaly
            .as_ref()
            .filter(|anomaly| anomaly.is_material())
        else {
            return Ok(None);
        };
        let snapshot_id = evaluation
            .current_snapshot_id
            .as_ref()
            .ok_or_else(|| "Material anomaly has no current snapshot".to_string())?;
        let snapshot = self
            .snapshots
            .iter()
            .find(|snapshot| &snapshot.id == snapshot_id)
            .ok_or_else(|| "Material anomaly snapshot was not retained".to_string())?;
        let receipt = snapshot
            .receipt
            .as_ref()
            .ok_or_else(|| "Material anomaly has no provider receipt".to_string())?;
        let baseline = evaluation
            .baseline
            .as_ref()
            .ok_or_else(|| "Material anomaly has no baseline".to_string())?;
        let baseline_start = baseline
            .exact_windows
            .iter()
            .map(|window| window.start_unix_ms)
            .min()
            .ok_or_else(|| "Material anomaly has no baseline window".to_string())?;
        let baseline_end = baseline
            .exact_windows
            .iter()
            .map(|window| window.end_unix_ms)
            .max()
            .ok_or_else(|| "Material anomaly has no baseline window".to_string())?;
        let fingerprint = format!(
            "analytics-{:016x}",
            stable_hash(
                format!(
                    "{}|{}|{}",
                    evaluation.query.fingerprint()?,
                    snapshot.id,
                    anomaly.signed_delta_scaled
                )
                .as_bytes()
            )
        );
        let direction = classification_label(anomaly.classification);
        let summary = format!(
            "{} was {} in the exact window {}-{} versus the aligned baseline {}-{}.",
            evaluation.query.metric.name,
            direction,
            evaluation.query.window.start_unix_ms,
            evaluation.query.window.end_unix_ms,
            baseline_start,
            baseline_end
        );
        let confidence = recommendation_confidence(anomaly.confidence.basis_points);
        let urgency = recommendation_urgency(anomaly);
        let evidence = RecommendationEvidence {
            id: EvidenceId::new(format!("evidence-{fingerprint}"))?,
            source: EvidenceSource::Runtime {
                component: "analytics".into(),
                snapshot_id: snapshot.id.to_string(),
            },
            summary: format!(
                "{summary} This is a measured association and does not establish causation."
            ),
            observed_at_unix_ms: snapshot.captured_at_unix_ms,
            verdict: EvidenceVerdict::Verified,
            basis: EvidenceBasis::Direct,
            confidence: EvidenceConfidence {
                basis_points: anomaly.confidence.basis_points,
                rationale: anomaly.confidence.rationale.clone(),
            },
            claim_basis: RecommendationClaimBasis::Correlation,
            causal_method: None,
            metric_comparison: Some(MetricComparison {
                metric: evaluation.query.metric.name.clone(),
                current_value: anomaly.current.display(),
                baseline_value: anomaly.baseline.display(),
                unit: evaluation.query.metric.unit.label().into(),
                current_period_start_unix_ms: evaluation.query.window.start_unix_ms,
                current_period_end_unix_ms: evaluation.query.window.end_unix_ms,
                baseline_period_start_unix_ms: baseline_start,
                baseline_period_end_unix_ms: baseline_end,
                sample_size: snapshot
                    .observation
                    .as_ref()
                    .map(|observation| observation.sample_size),
            }),
            material_fingerprint: fingerprint.clone(),
            references: vec![EvidenceReference::Api {
                provider: provider_label(receipt.provider).into(),
                reference_id: receipt.id.to_string(),
            }],
        };
        let domain = match receipt.provider {
            AnalyticsProvider::YoutubeAnalytics => RecommendationDomain::YoutubeAnalytics,
            AnalyticsProvider::LocalApplication | AnalyticsProvider::Fixture => {
                RecommendationDomain::ApplicationAnalytics
            }
        };
        let candidate = RecommendationCandidate {
            id: RecommendationId::new(format!("recommendation-{fingerprint}"))?,
            subject_key: format!(
                "analytics:{}:{:016x}",
                evaluation.query.metric.id,
                stable_hash(
                    serde_json::to_vec(&evaluation.query.dimensions)
                        .map_err(|error| error.to_string())?
                        .as_slice()
                )
            ),
            title: format!("{} anomaly observed", evaluation.query.metric.name),
            summary,
            rationale: "The comparison is evidence-backed and may warrant inspection. It is correlation-safe and does not assign a cause.".into(),
            evidence: vec![evidence],
            confidence,
            urgency,
            category: RecommendationCategory::Anomaly,
            domain,
            claim_basis: RecommendationClaimBasis::Correlation,
            expected_benefit: Some(
                "Inspecting the measured change may identify a useful next action".into(),
            ),
            risk: Some(
                "The observed association may be noise or may have an unmeasured explanation"
                    .into(),
            ),
            proposed_action: Some(RecommendationActionIntent {
                tool_id: "eevee.runtime.inspect".into(),
                arguments: serde_json::json!({}),
                exact_scope: format!("analytics evaluation {}", evaluation.id),
                consequence: "Read the current Eevee runtime state without modifying it".into(),
            }),
            ranking: RecommendationRankingSignals {
                relevance_basis_points: 9_000,
                expected_benefit_basis_points: 7_500,
                estimated_cost_basis_points: 1_000,
            },
            created_at_unix_ms,
            expires_at_unix_ms: created_at_unix_ms.checked_add(7 * 24 * 60 * 60 * 1_000),
        };
        candidate.validate()?;
        Ok(Some(candidate))
    }

    pub fn validate_durable_state(&self) -> Result<(), String> {
        if self.schema_version != ANALYTICS_SERVICE_SCHEMA_VERSION {
            return Err(format!(
                "Unsupported analytics service schema version: {}",
                self.schema_version
            ));
        }
        if self.receipts.len() > MAX_ANALYTICS_RECEIPTS
            || self.snapshots.len() > MAX_ANALYTICS_SNAPSHOTS
            || self.evaluations.len() > MAX_ANALYTICS_EVALUATIONS
        {
            return Err("Analytics durable history exceeds its configured bound".into());
        }
        if self.next_sequence == 0 {
            return Err("Analytics next sequence must be positive".into());
        }
        for (id, source) in &self.sources {
            source.validate()?;
            if id != &source.id {
                return Err("Analytics source map key does not match its source id".into());
            }
        }
        for receipt in &self.receipts {
            receipt.validate()?;
        }
        for snapshot in &self.snapshots {
            snapshot.validate()?;
            if !self.sources.contains_key(&snapshot.query.source_id) {
                return Err("Persisted analytics snapshot references an unknown source".into());
            }
        }
        for evaluation in &self.evaluations {
            evaluation.validate()?;
            if let Some(snapshot_id) = &evaluation.current_snapshot_id
                && !self
                    .snapshots
                    .iter()
                    .any(|snapshot| &snapshot.id == snapshot_id)
            {
                return Err("Persisted analytics evaluation references a missing snapshot".into());
            }
        }
        ensure_unique(
            self.receipts.iter().map(|receipt| receipt.id.as_str()),
            "analytics receipt",
        )?;
        ensure_unique(
            self.snapshots.iter().map(|snapshot| snapshot.id.as_str()),
            "analytics snapshot",
        )?;
        ensure_unique(
            self.evaluations
                .iter()
                .map(|evaluation| evaluation.id.as_str()),
            "analytics evaluation",
        )
    }

    pub fn to_durable_json(&self) -> Result<String, String> {
        self.validate_durable_state()?;
        serde_json::to_string(self).map_err(|error| error.to_string())
    }

    pub fn from_durable_json(value: &str) -> Result<Self, String> {
        let service: Self = serde_json::from_str(value).map_err(|error| error.to_string())?;
        service.validate_durable_state()?;
        Ok(service)
    }

    fn baseline_for(
        &self,
        current: &AnalyticsSnapshot,
        calculated_at_unix_ms: u64,
    ) -> Result<Option<BaselineAssessment>, String> {
        let mut comparable = self
            .snapshots
            .iter()
            .filter(|snapshot| {
                snapshot.id != current.id
                    && snapshot.availability.is_available()
                    && current.query.comparable_to(&snapshot.query)
                    && snapshot.query.window.end_unix_ms <= current.query.window.start_unix_ms
            })
            .collect::<Vec<_>>();
        comparable.sort_by_key(|snapshot| {
            (
                Reverse(snapshot.query.window.end_unix_ms),
                snapshot.id.clone(),
            )
        });
        let selected = match current.query.baseline {
            BaselineStrategy::AlignedPreviousWindow => {
                let required = current.query.window.immediately_preceding()?;
                comparable
                    .into_iter()
                    .find(|snapshot| snapshot.query.window == required)
                    .map(|snapshot| vec![snapshot])
                    .unwrap_or_default()
            }
            BaselineStrategy::RollingMedianMad {
                comparable_windows,
                minimum_windows,
            } => {
                let duration = current.query.window.duration_ms();
                let mut required_end = current.query.window.start_unix_ms;
                let mut selected = Vec::new();
                for _ in 0..comparable_windows {
                    let Some(required_start) = required_end.checked_sub(duration) else {
                        break;
                    };
                    let Some(snapshot) = comparable.iter().copied().find(|snapshot| {
                        snapshot.query.window.start_unix_ms == required_start
                            && snapshot.query.window.end_unix_ms == required_end
                    }) else {
                        break;
                    };
                    selected.push(snapshot);
                    required_end = required_start;
                }
                if selected.len() < usize::from(minimum_windows) {
                    Vec::new()
                } else {
                    selected
                }
            }
        };
        if selected.is_empty() {
            return Ok(None);
        }
        let mut values = Vec::with_capacity(selected.len());
        let mut sample_size = 0_u64;
        let scale = current
            .observation
            .as_ref()
            .ok_or_else(|| "Current snapshot has no observation".to_string())?
            .value
            .scale_power;
        let mut confidence = current.confidence.basis_points;
        for snapshot in &selected {
            let observation = snapshot
                .observation
                .as_ref()
                .ok_or_else(|| "Available baseline snapshot lost its observation".to_string())?;
            if observation.value.scale_power != scale {
                return Ok(None);
            }
            values.push(observation.value.scaled_value);
            sample_size = sample_size.saturating_add(observation.sample_size);
            confidence = confidence.min(snapshot.confidence.basis_points);
        }
        let (method, value, mad) = match current.query.baseline {
            BaselineStrategy::AlignedPreviousWindow => {
                (BaselineMethod::AlignedPreviousWindow, values[0], None)
            }
            BaselineStrategy::RollingMedianMad { .. } => {
                let median = median_i64(&mut values);
                let mut deviations = values
                    .iter()
                    .map(|value| value.abs_diff(median))
                    .collect::<Vec<_>>();
                let mad = median_u64(&mut deviations);
                (BaselineMethod::RollingMedianMad, median, Some(mad))
            }
        };
        let baseline = BaselineAssessment {
            method,
            exact_windows: selected
                .iter()
                .map(|snapshot| snapshot.query.window)
                .collect(),
            value: MetricValue {
                scaled_value: value,
                scale_power: scale,
            },
            sample_size,
            median_absolute_deviation_scaled: mad,
            confidence: AnalyticsConfidence {
                basis_points: confidence,
                rationale: match method {
                    BaselineMethod::AlignedPreviousWindow => {
                        "Exact immediately preceding comparable window".into()
                    }
                    BaselineMethod::RollingMedianMad => {
                        "Contiguous aligned windows summarized by median and MAD".into()
                    }
                },
            },
            calculated_at_unix_ms,
        };
        baseline.validate()?;
        Ok(Some(baseline))
    }

    fn finish_evaluation(
        &mut self,
        evaluation: AnalyticsEvaluation,
    ) -> Result<AnalyticsEvaluation, String> {
        evaluation.validate()?;
        self.evaluations.push(evaluation.clone());
        trim_front(&mut self.evaluations, MAX_ANALYTICS_EVALUATIONS);
        Ok(evaluation)
    }

    fn take_sequence(&mut self) -> u64 {
        let sequence = self.next_sequence.max(1);
        self.next_sequence = sequence.saturating_add(1).max(1);
        sequence
    }
}

fn local_metric_value(
    query: &AnalyticsQuery,
    input: &LocalApplicationAnalyticsInput<'_>,
) -> Result<(MetricValue, u64, u64), String> {
    let in_window = |timestamp: u64| {
        timestamp >= query.window.start_unix_ms && timestamp < query.window.end_unix_ms
    };
    match query.metric.id.as_str() {
        "runtime-tasks-created" => {
            require_metric(query, MetricUnit::Count)?;
            let sessions = input
                .sessions
                .iter()
                .filter(|session| in_window(session.started_at_unix_ms))
                .collect::<Vec<_>>();
            let value = sessions
                .iter()
                .map(|session| session.tasks_created)
                .sum::<u64>();
            Ok((
                MetricValue::integer(saturating_i64(value)),
                sessions.len() as u64,
                0,
            ))
        }
        "runtime-task-completion-rate" => {
            require_metric(query, MetricUnit::BasisPoints)?;
            let sessions = input
                .sessions
                .iter()
                .filter(|session| in_window(session.started_at_unix_ms));
            let (created, completed) = sessions.fold((0_u64, 0_u64), |totals, session| {
                (
                    totals.0.saturating_add(session.tasks_created),
                    totals.1.saturating_add(session.tasks_completed),
                )
            });
            Ok((
                MetricValue::integer(rate_basis_points(completed, created)),
                created,
                0,
            ))
        }
        "goal-completion-rate" => {
            require_metric(query, MetricUnit::BasisPoints)?;
            let goals = input
                .goals
                .goals()
                .filter(|goal| in_window(goal.created_at_unix_ms))
                .collect::<Vec<_>>();
            let completed = goals
                .iter()
                .filter(|goal| goal.status == GoalStatus::Completed)
                .count() as u64;
            Ok((
                MetricValue::integer(rate_basis_points(completed, goals.len() as u64)),
                goals.len() as u64,
                0,
            ))
        }
        "audit-domain-events" => {
            require_metric(query, MetricUnit::Count)?;
            Ok((
                MetricValue::integer(saturating_i64(input.audit.domain_event_count)),
                1,
                0,
            ))
        }
        "audit-events" => {
            require_metric(query, MetricUnit::Count)?;
            Ok((
                MetricValue::integer(saturating_i64(input.audit.audit_event_count)),
                1,
                0,
            ))
        }
        "project-health-pass" => {
            require_metric(query, MetricUnit::BasisPoints)?;
            let Some(signal) = &input.project_health else {
                return Ok((MetricValue::integer(0), 0, 1));
            };
            validate_identifier("Project health report id", &signal.report_id)?;
            if !signal.verified || !in_window(signal.observed_at_unix_ms) {
                return Ok((MetricValue::integer(0), 0, 1));
            }
            Ok((
                MetricValue::integer(if signal.passed { 10_000 } else { 0 }),
                1,
                0,
            ))
        }
        other => Err(format!("unsupported local metric '{other}'")),
    }
}

fn require_metric(query: &AnalyticsQuery, unit: MetricUnit) -> Result<(), String> {
    if query.metric.unit != unit {
        return Err(format!(
            "metric '{}' requires unit '{}'",
            query.metric.id,
            unit.label()
        ));
    }
    Ok(())
}

fn availability_outcome(availability: &AnalyticsAvailability) -> AnalyticsEvaluationOutcome {
    match availability {
        AnalyticsAvailability::MissingCredentials { credential } => {
            AnalyticsEvaluationOutcome::SourceUnavailable {
                reason: format!("Missing required credential '{credential}'"),
            }
        }
        AnalyticsAvailability::ProviderUnavailable { reason }
        | AnalyticsAvailability::InvalidReceipt { reason } => {
            AnalyticsEvaluationOutcome::SourceUnavailable {
                reason: reason.clone(),
            }
        }
        AnalyticsAvailability::Lagging {
            data_through_unix_ms,
            required_through_unix_ms,
            allowed_lag_ms,
        } => AnalyticsEvaluationOutcome::DataLagging {
            reason: format!(
                "Data through {data_through_unix_ms}; required {required_through_unix_ms} within {allowed_lag_ms}ms"
            ),
        },
        AnalyticsAvailability::MissingData { reason } => {
            AnalyticsEvaluationOutcome::InsufficientData {
                reason: reason.clone(),
            }
        }
        AnalyticsAvailability::InsufficientSamples { observed, required } => {
            AnalyticsEvaluationOutcome::InsufficientData {
                reason: format!("{observed} samples observed; {required} required"),
            }
        }
        AnalyticsAvailability::Available => AnalyticsEvaluationOutcome::InsufficientData {
            reason: "Available snapshot evaluation was not completed".into(),
        },
    }
}

fn assess_anomaly(
    current: &MetricObservation,
    baseline: &BaselineAssessment,
    direction: MetricDirection,
    threshold: AnomalyThreshold,
) -> AnomalyAssessment {
    let delta_i128 =
        i128::from(current.value.scaled_value) - i128::from(baseline.value.scaled_value);
    let signed_delta_scaled = delta_i128.clamp(i128::from(i64::MIN), i128::from(i64::MAX)) as i64;
    let absolute_delta = signed_delta_scaled.unsigned_abs();
    let relative_delta_basis_points = if baseline.value.scaled_value == 0 {
        Some(if signed_delta_scaled < 0 {
            i64::MIN
        } else {
            i64::MAX
        })
    } else {
        let relative = delta_i128.saturating_mul(10_000)
            / i128::from(baseline.value.scaled_value.unsigned_abs());
        Some(relative.clamp(i128::from(i64::MIN), i128::from(i64::MAX)) as i64)
    };
    let robust_z_milli = baseline
        .median_absolute_deviation_scaled
        .filter(|mad| *mad > 0)
        .map(|mad| {
            (u128::from(absolute_delta).saturating_mul(674_500) / u128::from(mad))
                .min(u128::from(u64::MAX)) as u64
        });
    let (method, threshold_crossed) = if let Some(robust_z) = robust_z_milli {
        (
            AnomalyMethod::RobustMedianAbsoluteDeviation,
            robust_z >= threshold.robust_z_milli,
        )
    } else {
        (
            AnomalyMethod::RelativeDelta,
            relative_delta_basis_points
                .map(i64::unsigned_abs)
                .is_some_and(|delta| delta >= threshold.relative_delta_basis_points),
        )
    };
    let material = absolute_delta > threshold.noise_floor_scaled && threshold_crossed;
    let classification = if !material {
        AnomalyClassification::WithinExpectedNoise
    } else {
        classify_delta(signed_delta_scaled, direction)
    };
    let confidence = if material {
        baseline.confidence.basis_points.min(9_500)
    } else {
        baseline.confidence.basis_points.min(9_000)
    };
    AnomalyAssessment {
        classification,
        method,
        threshold,
        current: current.value,
        baseline: baseline.value,
        signed_delta_scaled,
        relative_delta_basis_points,
        robust_z_milli,
        confidence: AnalyticsConfidence {
            basis_points: confidence,
            rationale: match method {
                AnomalyMethod::RelativeDelta => {
                    "Exact aligned-window relative delta with an explicit noise floor".into()
                }
                AnomalyMethod::RobustMedianAbsoluteDeviation => {
                    "Median absolute deviation across contiguous aligned windows".into()
                }
            },
        },
        causation: CausationAssessment::CorrelationOnly,
    }
}

fn classify_delta(delta: i64, direction: MetricDirection) -> AnomalyClassification {
    match (delta >= 0, direction) {
        (true, MetricDirection::HigherIsBetter) | (false, MetricDirection::LowerIsBetter) => {
            AnomalyClassification::Improvement
        }
        (false, MetricDirection::HigherIsBetter) | (true, MetricDirection::LowerIsBetter) => {
            AnomalyClassification::Regression
        }
        (true, MetricDirection::Neutral) => AnomalyClassification::Spike,
        (false, MetricDirection::Neutral) => AnomalyClassification::Drop,
    }
}

fn classification_label(classification: AnomalyClassification) -> &'static str {
    match classification {
        AnomalyClassification::WithinExpectedNoise => "within expected noise",
        AnomalyClassification::Improvement => "higher in a favorable direction",
        AnomalyClassification::Regression => "changed in an unfavorable direction",
        AnomalyClassification::Spike => "higher",
        AnomalyClassification::Drop => "lower",
    }
}

fn recommendation_confidence(basis_points: u16) -> RecommendationConfidence {
    match basis_points {
        0..=4_999 => RecommendationConfidence::Low,
        5_000..=7_999 => RecommendationConfidence::Medium,
        _ => RecommendationConfidence::High,
    }
}

fn recommendation_urgency(anomaly: &AnomalyAssessment) -> RecommendationUrgency {
    let magnitude = anomaly
        .relative_delta_basis_points
        .map(i64::unsigned_abs)
        .unwrap_or_default();
    match (anomaly.classification, magnitude) {
        (AnomalyClassification::Regression, 5_000..) => RecommendationUrgency::High,
        (AnomalyClassification::Regression | AnomalyClassification::Drop, 2_000..) => {
            RecommendationUrgency::Medium
        }
        (AnomalyClassification::Improvement | AnomalyClassification::Spike, _) => {
            RecommendationUrgency::Low
        }
        _ => RecommendationUrgency::None,
    }
}

fn provider_label(provider: AnalyticsProvider) -> &'static str {
    match provider {
        AnalyticsProvider::LocalApplication => "eevee-local-analytics",
        AnalyticsProvider::YoutubeAnalytics => "youtube-analytics",
        AnalyticsProvider::Fixture => "analytics-fixture",
    }
}

fn rate_basis_points(numerator: u64, denominator: u64) -> i64 {
    if denominator == 0 {
        return 0;
    }
    ((u128::from(numerator).saturating_mul(10_000) / u128::from(denominator)).min(i64::MAX as u128))
        as i64
}

fn saturating_i64(value: u64) -> i64 {
    value.min(i64::MAX as u64) as i64
}

fn median_i64(values: &mut [i64]) -> i64 {
    values.sort_unstable();
    let middle = values.len() / 2;
    if values.len() % 2 == 1 {
        values[middle]
    } else {
        let left = i128::from(values[middle - 1]);
        let right = i128::from(values[middle]);
        ((left + right) / 2).clamp(i128::from(i64::MIN), i128::from(i64::MAX)) as i64
    }
}

fn median_u64(values: &mut [u64]) -> u64 {
    values.sort_unstable();
    let middle = values.len() / 2;
    if values.len() % 2 == 1 {
        values[middle]
    } else {
        ((u128::from(values[middle - 1]) + u128::from(values[middle])) / 2)
            .min(u128::from(u64::MAX)) as u64
    }
}

fn trim_front<T>(values: &mut Vec<T>, maximum: usize) {
    if values.len() > maximum {
        values.drain(..values.len() - maximum);
    }
}

fn ensure_unique<'a>(
    identifiers: impl Iterator<Item = &'a str>,
    label: &str,
) -> Result<(), String> {
    let mut seen = std::collections::BTreeSet::new();
    for identifier in identifiers {
        if !seen.insert(identifier) {
            return Err(format!("Duplicate {label} identifier '{identifier}'"));
        }
    }
    Ok(())
}

fn validate_identifier(label: &str, value: &str) -> Result<(), String> {
    if value.is_empty()
        || value.len() > 160
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b':'))
    {
        return Err(format!(
            "{label} must be a 1-160 character ASCII identifier"
        ));
    }
    Ok(())
}

fn stable_hash(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf29ce484222325_u64, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x100000001b3)
    })
}

const fn default_next_sequence() -> u64 {
    1
}

#[cfg(test)]
mod tests {
    use super::*;
    use eevee_actions::{
        AnalyticsQueryId, BaselineStrategy, MetricAggregation, MetricDefinition, MetricDirection,
        MetricId,
    };
    use std::collections::BTreeMap;

    fn query(
        id: &str,
        window: eevee_actions::ExactTimeWindow,
        baseline: BaselineStrategy,
    ) -> AnalyticsQuery {
        AnalyticsQuery {
            schema_version: ANALYTICS_SCHEMA_VERSION,
            id: AnalyticsQueryId::new(id).unwrap(),
            source_id: AnalyticsService::youtube_source_id(),
            metric: MetricDefinition {
                id: MetricId::new("views").unwrap(),
                name: "Video views".into(),
                unit: MetricUnit::Count,
                aggregation: MetricAggregation::Sum,
                direction: MetricDirection::HigherIsBetter,
            },
            dimensions: BTreeMap::from([("video".into(), "video-1".into())]),
            window,
            baseline,
            minimum_sample_size: 10,
            issued_at_unix_ms: window.end_unix_ms.saturating_add(1),
        }
    }

    fn fixture(query: &AnalyticsQuery, value: i64, samples: u64) -> YouTubeAnalyticsFixture {
        YouTubeAnalyticsFixture {
            query_fingerprint: query.fingerprint().unwrap(),
            provider_request_id: format!("request-{}", query.id),
            response_digest: format!("sha256-{}", query.id),
            data_through_unix_ms: query.window.end_unix_ms,
            observation: MetricObservation {
                value: MetricValue::integer(value),
                sample_size: samples,
                missing_samples: 0,
            },
        }
    }

    fn capture_fixture(
        service: &mut AnalyticsService,
        query: AnalyticsQuery,
        value: i64,
        samples: u64,
    ) -> AnalyticsSnapshot {
        service
            .capture_youtube(
                YouTubeAnalyticsRequest {
                    query: query.clone(),
                    credential_reference: "youtube-oauth".into(),
                },
                true,
                Some(fixture(&query, value, samples)),
                query.window.end_unix_ms + 100,
            )
            .unwrap()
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
    fn aligned_baseline_uses_only_the_exact_preceding_period() {
        let mut service = AnalyticsService::default();
        let previous = query(
            "views-previous",
            eevee_actions::ExactTimeWindow::new(1_000, 2_000).unwrap(),
            BaselineStrategy::AlignedPreviousWindow,
        );
        capture_fixture(&mut service, previous, 100, 20);
        let current = query(
            "views-current",
            eevee_actions::ExactTimeWindow::new(2_000, 3_000).unwrap(),
            BaselineStrategy::AlignedPreviousWindow,
        );
        let snapshot = capture_fixture(&mut service, current, 140, 20);

        let evaluation = service
            .evaluate_snapshot(&snapshot.id, threshold(), 3_200)
            .unwrap();

        assert_eq!(
            evaluation.outcome,
            AnalyticsEvaluationOutcome::AnomalyDetected
        );
        assert_eq!(
            evaluation.baseline.unwrap().exact_windows,
            vec![eevee_actions::ExactTimeWindow::new(1_000, 2_000).unwrap()]
        );
    }

    #[test]
    fn noise_floor_prevents_false_anomaly() {
        let mut service = AnalyticsService::default();
        let previous = query(
            "noise-previous",
            eevee_actions::ExactTimeWindow::new(1_000, 2_000).unwrap(),
            BaselineStrategy::AlignedPreviousWindow,
        );
        capture_fixture(&mut service, previous, 100, 20);
        let current = query(
            "noise-current",
            eevee_actions::ExactTimeWindow::new(2_000, 3_000).unwrap(),
            BaselineStrategy::AlignedPreviousWindow,
        );
        let snapshot = capture_fixture(&mut service, current, 104, 20);

        let evaluation = service
            .evaluate_snapshot(&snapshot.id, threshold(), 3_200)
            .unwrap();

        assert_eq!(
            evaluation.outcome,
            AnalyticsEvaluationOutcome::WithinExpectedNoise
        );
        assert_eq!(
            evaluation.anomaly.unwrap().classification,
            AnomalyClassification::WithinExpectedNoise
        );
    }

    #[test]
    fn missing_credentials_and_lag_are_recorded_honestly() {
        let mut service = AnalyticsService::default();
        let missing_query = query(
            "missing",
            eevee_actions::ExactTimeWindow::new(1_000, 2_000).unwrap(),
            BaselineStrategy::AlignedPreviousWindow,
        );
        let missing = service
            .capture_youtube(
                YouTubeAnalyticsRequest {
                    query: missing_query,
                    credential_reference: "youtube-oauth".into(),
                },
                false,
                None,
                2_100,
            )
            .unwrap();
        let missing_evaluation = service
            .evaluate_snapshot(&missing.id, threshold(), 2_200)
            .unwrap();
        assert!(matches!(
            missing_evaluation.outcome,
            AnalyticsEvaluationOutcome::SourceUnavailable { .. }
        ));

        let mut lag_query = query(
            "lag",
            eevee_actions::ExactTimeWindow::new(1_000, 48 * 60 * 60 * 1_000 + 2_000).unwrap(),
            BaselineStrategy::AlignedPreviousWindow,
        );
        lag_query.minimum_sample_size = 1;
        let mut lag_fixture = fixture(&lag_query, 100, 10);
        lag_fixture.data_through_unix_ms = 1_000;
        let lag = service
            .capture_youtube(
                YouTubeAnalyticsRequest {
                    query: lag_query,
                    credential_reference: "youtube-oauth".into(),
                },
                true,
                Some(lag_fixture),
                48 * 60 * 60 * 1_000 + 3_000,
            )
            .unwrap();
        let lag_evaluation = service
            .evaluate_snapshot(&lag.id, threshold(), 48 * 60 * 60 * 1_000 + 4_000)
            .unwrap();
        assert!(matches!(
            lag_evaluation.outcome,
            AnalyticsEvaluationOutcome::DataLagging { .. }
        ));
    }

    #[test]
    fn insufficient_samples_do_not_produce_anomaly() {
        let mut service = AnalyticsService::default();
        let current = query(
            "too-small",
            eevee_actions::ExactTimeWindow::new(2_000, 3_000).unwrap(),
            BaselineStrategy::AlignedPreviousWindow,
        );
        let snapshot = capture_fixture(&mut service, current, 1_000, 2);
        let evaluation = service
            .evaluate_snapshot(&snapshot.id, threshold(), 3_200)
            .unwrap();
        assert!(matches!(
            evaluation.outcome,
            AnalyticsEvaluationOutcome::InsufficientData { .. }
        ));
        assert!(evaluation.anomaly.is_none());
    }

    #[test]
    fn robust_baseline_uses_contiguous_windows_and_records_method_threshold() {
        let mut service = AnalyticsService::default();
        let strategy = BaselineStrategy::RollingMedianMad {
            comparable_windows: 5,
            minimum_windows: 5,
        };
        for (index, value) in [98, 100, 101, 99, 102].into_iter().enumerate() {
            let start = 1_000 + index as u64 * 1_000;
            let historical = query(
                &format!("rolling-{index}"),
                eevee_actions::ExactTimeWindow::new(start, start + 1_000).unwrap(),
                strategy,
            );
            capture_fixture(&mut service, historical, value, 20);
        }
        let current = query(
            "rolling-current",
            eevee_actions::ExactTimeWindow::new(6_000, 7_000).unwrap(),
            strategy,
        );
        let snapshot = capture_fixture(&mut service, current, 160, 20);
        let evaluation = service
            .evaluate_snapshot(&snapshot.id, threshold(), 7_200)
            .unwrap();
        let anomaly = evaluation.anomaly.unwrap();
        assert_eq!(anomaly.method, AnomalyMethod::RobustMedianAbsoluteDeviation);
        assert_eq!(anomaly.threshold, threshold());
        assert!(anomaly.robust_z_milli.unwrap() >= threshold().robust_z_milli);
    }

    #[test]
    fn material_anomaly_becomes_correlation_safe_recommendation_with_exact_periods() {
        let mut service = AnalyticsService::default();
        let previous = query(
            "rec-previous",
            eevee_actions::ExactTimeWindow::new(1_000, 2_000).unwrap(),
            BaselineStrategy::AlignedPreviousWindow,
        );
        capture_fixture(&mut service, previous, 100, 20);
        let current = query(
            "rec-current",
            eevee_actions::ExactTimeWindow::new(2_000, 3_000).unwrap(),
            BaselineStrategy::AlignedPreviousWindow,
        );
        let snapshot = capture_fixture(&mut service, current, 50, 20);
        let evaluation = service
            .evaluate_snapshot(&snapshot.id, threshold(), 3_200)
            .unwrap();

        let candidate = service
            .recommendation_candidate(&evaluation.id, 3_300)
            .unwrap()
            .unwrap();

        assert_eq!(candidate.claim_basis, RecommendationClaimBasis::Correlation);
        assert!(candidate.rationale.contains("does not assign a cause"));
        assert!(!candidate.rationale.contains(" caused "));
        let comparison = candidate.evidence[0].metric_comparison.as_ref().unwrap();
        assert_eq!(comparison.current_period_start_unix_ms, 2_000);
        assert_eq!(comparison.current_period_end_unix_ms, 3_000);
        assert_eq!(comparison.baseline_period_start_unix_ms, 1_000);
        assert_eq!(comparison.baseline_period_end_unix_ms, 2_000);
        candidate.validate().unwrap();
    }

    #[test]
    fn durable_json_round_trip_preserves_receipts_and_exact_windows() {
        let mut service = AnalyticsService::default();
        let query = query(
            "persist",
            eevee_actions::ExactTimeWindow::new(2_000, 3_000).unwrap(),
            BaselineStrategy::AlignedPreviousWindow,
        );
        capture_fixture(&mut service, query, 100, 20);
        let encoded = service.to_durable_json().unwrap();
        let restored = AnalyticsService::from_durable_json(&encoded).unwrap();
        assert_eq!(restored, service);
        assert_eq!(restored.receipts().len(), 1);
        assert_eq!(
            restored.snapshots()[0].query.window,
            eevee_actions::ExactTimeWindow::new(2_000, 3_000).unwrap()
        );
    }

    #[test]
    fn local_adapter_reads_durable_aggregates_and_reports_missing_project_health() {
        let mut service = AnalyticsService::default();
        let mut audit_query = query(
            "local-audit",
            eevee_actions::ExactTimeWindow::new(1_000, 2_000).unwrap(),
            BaselineStrategy::AlignedPreviousWindow,
        );
        audit_query.source_id = AnalyticsService::local_source_id();
        audit_query.metric = MetricDefinition {
            id: MetricId::new("audit-events").unwrap(),
            name: "Audit events".into(),
            unit: MetricUnit::Count,
            aggregation: MetricAggregation::Count,
            direction: MetricDirection::Neutral,
        };
        audit_query.minimum_sample_size = 1;
        let goals = GoalExecutionService::default();
        let snapshot = service
            .capture_local_application(
                audit_query,
                LocalApplicationAnalyticsInput {
                    sessions: &[],
                    goals: &goals,
                    audit: LocalAuditAggregate {
                        domain_event_count: 12,
                        audit_event_count: 7,
                    },
                    project_health: None,
                },
                2_100,
            )
            .unwrap();
        assert_eq!(snapshot.observation.unwrap().value, MetricValue::integer(7));
        assert!(!snapshot.receipt.unwrap().fixture);

        let mut health_query = query(
            "local-health-missing",
            eevee_actions::ExactTimeWindow::new(2_000, 3_000).unwrap(),
            BaselineStrategy::AlignedPreviousWindow,
        );
        health_query.source_id = AnalyticsService::local_source_id();
        health_query.metric = MetricDefinition {
            id: MetricId::new("project-health-pass").unwrap(),
            name: "Project health pass".into(),
            unit: MetricUnit::BasisPoints,
            aggregation: MetricAggregation::LastValue,
            direction: MetricDirection::HigherIsBetter,
        };
        health_query.minimum_sample_size = 1;
        let missing = service
            .capture_local_application(
                health_query,
                LocalApplicationAnalyticsInput {
                    sessions: &[],
                    goals: &goals,
                    audit: LocalAuditAggregate {
                        domain_event_count: 0,
                        audit_event_count: 0,
                    },
                    project_health: None,
                },
                3_100,
            )
            .unwrap();
        assert!(matches!(
            missing.availability,
            AnalyticsAvailability::InsufficientSamples {
                observed: 0,
                required: 1
            }
        ));
        assert!(missing.observation.is_none());
    }

    #[test]
    fn youtube_credentials_without_a_provider_response_never_invent_data() {
        let mut service = AnalyticsService::default();
        let query = query(
            "no-provider-response",
            eevee_actions::ExactTimeWindow::new(1_000, 2_000).unwrap(),
            BaselineStrategy::AlignedPreviousWindow,
        );
        let snapshot = service
            .capture_youtube(
                YouTubeAnalyticsRequest {
                    query,
                    credential_reference: "youtube-oauth".into(),
                },
                true,
                None,
                2_100,
            )
            .unwrap();
        assert!(matches!(
            snapshot.availability,
            AnalyticsAvailability::ProviderUnavailable { .. }
        ));
        assert!(snapshot.observation.is_none());
        assert!(snapshot.receipt.is_none());
    }

    #[test]
    fn future_durable_service_version_fails_closed() {
        let service = AnalyticsService::default();
        let mut value = serde_json::to_value(&service).unwrap();
        value["schema_version"] = serde_json::Value::from(ANALYTICS_SERVICE_SCHEMA_VERSION + 1);
        let error = AnalyticsService::from_durable_json(&serde_json::to_string(&value).unwrap())
            .unwrap_err();
        assert!(error.contains("Unsupported analytics service schema version"));
    }
}
