use serde::{Deserialize, Serialize};
use std::cmp::Reverse;
use std::collections::BTreeMap;

pub const ANALYTICS_SCHEMA_VERSION: u16 = 1;
pub const MAX_ANALYTICS_DIMENSIONS: usize = 16;
pub const MAX_ANALYTICS_RECEIPTS: usize = 512;
pub const MAX_ANALYTICS_SNAPSHOTS: usize = 512;
pub const MAX_ANALYTICS_EVALUATIONS: usize = 256;

const MAX_IDENTIFIER_BYTES: usize = 160;
const MAX_TEXT_CHARS: usize = 2_000;

macro_rules! identifier {
    ($name:ident) => {
        #[derive(Clone, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
        #[serde(transparent)]
        pub struct $name(String);

        impl $name {
            pub fn new(value: impl Into<String>) -> Result<Self, String> {
                let value = value.into();
                validate_identifier(stringify!($name), &value)?;
                Ok(Self(value))
            }

            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl std::fmt::Display for $name {
            fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str(&self.0)
            }
        }
    };
}

identifier!(AnalyticsSourceId);
identifier!(AnalyticsQueryId);
identifier!(AnalyticsReceiptId);
identifier!(AnalyticsSnapshotId);
identifier!(AnalyticsEvaluationId);
identifier!(MetricId);

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AnalyticsProvider {
    LocalApplication,
    YoutubeAnalytics,
    Fixture,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum SourceAvailability {
    Available,
    MissingCredentials { credential: String },
    Unavailable { reason: String },
    Disabled { reason: String },
}

impl SourceAvailability {
    pub fn validate(&self) -> Result<(), String> {
        match self {
            Self::Available => Ok(()),
            Self::MissingCredentials { credential } => {
                validate_text("Missing credential", credential)
            }
            Self::Unavailable { reason } | Self::Disabled { reason } => {
                validate_text("Source availability reason", reason)
            }
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AnalyticsSource {
    pub schema_version: u16,
    pub id: AnalyticsSourceId,
    pub provider: AnalyticsProvider,
    pub provider_version: String,
    pub description: String,
    pub availability: SourceAvailability,
    #[serde(default)]
    pub required_credentials: Vec<String>,
    pub expected_lag_ms: u64,
    pub registered_at_unix_ms: u64,
}

impl AnalyticsSource {
    pub fn validate(&self) -> Result<(), String> {
        require_schema_version(self.schema_version)?;
        validate_identifier("Analytics source id", self.id.as_str())?;
        validate_identifier("Analytics provider version", &self.provider_version)?;
        validate_text("Analytics source description", &self.description)?;
        self.availability.validate()?;
        if self.registered_at_unix_ms == 0 {
            return Err("Analytics source requires a registration timestamp".into());
        }
        if self.required_credentials.len() > 16 {
            return Err("Analytics source cannot require more than 16 credentials".into());
        }
        for credential in &self.required_credentials {
            validate_identifier("Analytics credential requirement", credential)?;
        }
        if self.provider == AnalyticsProvider::LocalApplication
            && !self.required_credentials.is_empty()
        {
            return Err("Local application analytics cannot require provider credentials".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", content = "name", rename_all = "snake_case")]
pub enum MetricUnit {
    Count,
    Milliseconds,
    Bytes,
    BasisPoints,
    Ratio,
    Custom(String),
}

impl MetricUnit {
    pub fn label(&self) -> &str {
        match self {
            Self::Count => "count",
            Self::Milliseconds => "milliseconds",
            Self::Bytes => "bytes",
            Self::BasisPoints => "basis_points",
            Self::Ratio => "ratio",
            Self::Custom(value) => value,
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        if let Self::Custom(value) = self {
            validate_identifier("Custom metric unit", value)?;
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MetricAggregation {
    Count,
    Sum,
    Average,
    Rate,
    LastValue,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MetricDirection {
    HigherIsBetter,
    LowerIsBetter,
    Neutral,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct MetricDefinition {
    pub id: MetricId,
    pub name: String,
    pub unit: MetricUnit,
    pub aggregation: MetricAggregation,
    pub direction: MetricDirection,
}

impl MetricDefinition {
    pub fn validate(&self) -> Result<(), String> {
        validate_identifier("Metric id", self.id.as_str())?;
        validate_text("Metric name", &self.name)?;
        self.unit.validate()
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ExactTimeWindow {
    pub start_unix_ms: u64,
    pub end_unix_ms: u64,
}

impl ExactTimeWindow {
    pub fn new(start_unix_ms: u64, end_unix_ms: u64) -> Result<Self, String> {
        let window = Self {
            start_unix_ms,
            end_unix_ms,
        };
        window.validate()?;
        Ok(window)
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.start_unix_ms >= self.end_unix_ms {
            return Err("Analytics windows must have a positive exact duration".into());
        }
        Ok(())
    }

    pub fn duration_ms(self) -> u64 {
        self.end_unix_ms.saturating_sub(self.start_unix_ms)
    }

    pub fn immediately_preceding(self) -> Result<Self, String> {
        self.validate()?;
        let duration = self.duration_ms();
        let start = self
            .start_unix_ms
            .checked_sub(duration)
            .ok_or_else(|| "Analytics baseline window underflowed Unix time".to_string())?;
        Self::new(start, self.start_unix_ms)
    }

    pub fn is_immediately_before(self, next: Self) -> bool {
        self.end_unix_ms == next.start_unix_ms && self.duration_ms() == next.duration_ms()
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "method", rename_all = "snake_case")]
pub enum BaselineStrategy {
    AlignedPreviousWindow,
    RollingMedianMad {
        comparable_windows: u16,
        minimum_windows: u16,
    },
}

impl BaselineStrategy {
    pub fn validate(self) -> Result<(), String> {
        if let Self::RollingMedianMad {
            comparable_windows,
            minimum_windows,
        } = self
        {
            if comparable_windows == 0 || minimum_windows == 0 {
                return Err("Rolling baselines require at least one window".into());
            }
            if minimum_windows > comparable_windows {
                return Err(
                    "Rolling baseline minimum windows cannot exceed comparable windows".into(),
                );
            }
            if comparable_windows > 64 {
                return Err("Rolling baselines cannot inspect more than 64 windows".into());
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AnalyticsQuery {
    pub schema_version: u16,
    pub id: AnalyticsQueryId,
    pub source_id: AnalyticsSourceId,
    pub metric: MetricDefinition,
    #[serde(default)]
    pub dimensions: BTreeMap<String, String>,
    pub window: ExactTimeWindow,
    pub baseline: BaselineStrategy,
    pub minimum_sample_size: u64,
    pub issued_at_unix_ms: u64,
}

impl AnalyticsQuery {
    pub fn validate(&self) -> Result<(), String> {
        require_schema_version(self.schema_version)?;
        validate_identifier("Analytics query id", self.id.as_str())?;
        validate_identifier("Analytics source id", self.source_id.as_str())?;
        self.metric.validate()?;
        self.window.validate()?;
        self.baseline.validate()?;
        if self.minimum_sample_size == 0 {
            return Err("Analytics queries require a positive minimum sample size".into());
        }
        if self.issued_at_unix_ms == 0 {
            return Err("Analytics queries require an issue timestamp".into());
        }
        validate_dimensions(&self.dimensions)
    }

    pub fn fingerprint(&self) -> Result<String, String> {
        self.validate()?;
        let encoded = serde_json::to_vec(self).map_err(|error| error.to_string())?;
        Ok(format!("analytics-query-v1-{:016x}", stable_hash(&encoded)))
    }

    pub fn comparable_to(&self, other: &Self) -> bool {
        self.source_id == other.source_id
            && self.metric == other.metric
            && self.dimensions == other.dimensions
            && self.window.duration_ms() == other.window.duration_ms()
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ProviderReceipt {
    pub schema_version: u16,
    pub id: AnalyticsReceiptId,
    pub provider: AnalyticsProvider,
    pub provider_request_id: String,
    pub provider_version: String,
    pub query_fingerprint: String,
    pub response_digest: String,
    pub received_at_unix_ms: u64,
    pub data_through_unix_ms: u64,
    pub fixture: bool,
}

impl ProviderReceipt {
    pub fn validate(&self) -> Result<(), String> {
        require_schema_version(self.schema_version)?;
        validate_identifier("Analytics receipt id", self.id.as_str())?;
        validate_identifier("Analytics provider request id", &self.provider_request_id)?;
        validate_identifier("Analytics provider version", &self.provider_version)?;
        validate_identifier("Analytics query fingerprint", &self.query_fingerprint)?;
        validate_identifier("Analytics response digest", &self.response_digest)?;
        if self.received_at_unix_ms == 0 || self.data_through_unix_ms == 0 {
            return Err("Provider receipts require receive and data-through timestamps".into());
        }
        if self.data_through_unix_ms > self.received_at_unix_ms {
            return Err("Provider data-through time cannot be later than receipt time".into());
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct MetricValue {
    pub scaled_value: i64,
    pub scale_power: u8,
}

impl MetricValue {
    pub fn integer(value: i64) -> Self {
        Self {
            scaled_value: value,
            scale_power: 0,
        }
    }

    pub fn validate(self) -> Result<(), String> {
        if self.scale_power > 9 {
            return Err("Metric values cannot exceed nine decimal places".into());
        }
        Ok(())
    }

    pub fn display(self) -> String {
        if self.scale_power == 0 {
            return self.scaled_value.to_string();
        }
        let divisor = 10_i64.pow(u32::from(self.scale_power));
        let sign = if self.scaled_value < 0 { "-" } else { "" };
        let absolute = self.scaled_value.saturating_abs();
        format!(
            "{sign}{}.{:0width$}",
            absolute / divisor,
            absolute % divisor,
            width = usize::from(self.scale_power)
        )
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct MetricObservation {
    pub value: MetricValue,
    pub sample_size: u64,
    pub missing_samples: u64,
}

impl MetricObservation {
    pub fn validate(&self) -> Result<(), String> {
        self.value.validate()?;
        if self.sample_size == 0 {
            return Err("Metric observations require at least one sample".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum AnalyticsAvailability {
    Available,
    MissingCredentials {
        credential: String,
    },
    ProviderUnavailable {
        reason: String,
    },
    MissingData {
        reason: String,
    },
    Lagging {
        data_through_unix_ms: u64,
        required_through_unix_ms: u64,
        allowed_lag_ms: u64,
    },
    InsufficientSamples {
        observed: u64,
        required: u64,
    },
    InvalidReceipt {
        reason: String,
    },
}

impl AnalyticsAvailability {
    pub fn is_available(&self) -> bool {
        matches!(self, Self::Available)
    }

    pub fn validate(&self) -> Result<(), String> {
        match self {
            Self::Available => Ok(()),
            Self::MissingCredentials { credential } => {
                validate_text("Missing analytics credential", credential)
            }
            Self::ProviderUnavailable { reason }
            | Self::MissingData { reason }
            | Self::InvalidReceipt { reason } => {
                validate_text("Analytics availability reason", reason)
            }
            Self::Lagging {
                data_through_unix_ms,
                required_through_unix_ms,
                ..
            } => {
                if data_through_unix_ms >= required_through_unix_ms {
                    return Err(
                        "Lagging analytics must identify data behind the required time".into(),
                    );
                }
                Ok(())
            }
            Self::InsufficientSamples { observed, required } => {
                if *required == 0 || observed >= required {
                    return Err(
                        "Insufficient-sample analytics must be below a positive requirement".into(),
                    );
                }
                Ok(())
            }
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum AnalyticsLag {
    Current { lag_ms: u64 },
    Delayed { lag_ms: u64, allowed_lag_ms: u64 },
    Unknown,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AnalyticsConfidence {
    pub basis_points: u16,
    pub rationale: String,
}

impl AnalyticsConfidence {
    pub fn validate(&self) -> Result<(), String> {
        if self.basis_points > 10_000 {
            return Err("Analytics confidence cannot exceed 10,000 basis points".into());
        }
        validate_text("Analytics confidence rationale", &self.rationale)
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AnalyticsSnapshot {
    pub schema_version: u16,
    pub id: AnalyticsSnapshotId,
    pub query: AnalyticsQuery,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub receipt: Option<ProviderReceipt>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observation: Option<MetricObservation>,
    pub availability: AnalyticsAvailability,
    pub lag: AnalyticsLag,
    pub confidence: AnalyticsConfidence,
    pub captured_at_unix_ms: u64,
}

impl AnalyticsSnapshot {
    pub fn validate(&self) -> Result<(), String> {
        require_schema_version(self.schema_version)?;
        validate_identifier("Analytics snapshot id", self.id.as_str())?;
        self.query.validate()?;
        self.availability.validate()?;
        self.confidence.validate()?;
        if self.captured_at_unix_ms == 0 {
            return Err("Analytics snapshots require a capture timestamp".into());
        }
        match (
            self.availability.is_available(),
            self.receipt.as_ref(),
            self.observation.as_ref(),
        ) {
            (true, Some(receipt), Some(observation)) => {
                receipt.validate()?;
                observation.validate()?;
                if receipt.query_fingerprint != self.query.fingerprint()? {
                    return Err("Provider receipt is not bound to the exact analytics query".into());
                }
                if receipt.data_through_unix_ms < self.query.window.end_unix_ms {
                    return Err(
                        "Available analytics receipt does not cover the exact query window".into(),
                    );
                }
                if observation.sample_size < self.query.minimum_sample_size {
                    return Err(
                        "Available analytics snapshot does not meet its minimum sample size".into(),
                    );
                }
            }
            (true, _, _) => {
                return Err(
                    "Available analytics requires a provider receipt and metric observation".into(),
                );
            }
            (false, None, None) => {}
            (false, Some(receipt), None) => {
                receipt.validate()?;
                if receipt.query_fingerprint != self.query.fingerprint()? {
                    return Err("Provider receipt is not bound to the exact analytics query".into());
                }
                if receipt.received_at_unix_ms > self.captured_at_unix_ms {
                    return Err(
                        "Provider receipt cannot be recorded after its analytics snapshot".into(),
                    );
                }
            }
            (false, _, Some(_)) => {
                return Err("Unavailable analytics cannot include a trusted observation".into());
            }
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BaselineMethod {
    AlignedPreviousWindow,
    RollingMedianMad,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct BaselineAssessment {
    pub method: BaselineMethod,
    pub exact_windows: Vec<ExactTimeWindow>,
    pub value: MetricValue,
    pub sample_size: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub median_absolute_deviation_scaled: Option<u64>,
    pub confidence: AnalyticsConfidence,
    pub calculated_at_unix_ms: u64,
}

impl BaselineAssessment {
    pub fn validate(&self) -> Result<(), String> {
        if self.exact_windows.is_empty() || self.exact_windows.len() > 64 {
            return Err("Analytics baselines require 1-64 exact windows".into());
        }
        for window in &self.exact_windows {
            window.validate()?;
        }
        self.value.validate()?;
        if self.sample_size == 0 {
            return Err("Analytics baselines require supporting samples".into());
        }
        self.confidence.validate()?;
        if self.calculated_at_unix_ms == 0 {
            return Err("Analytics baselines require a calculation timestamp".into());
        }
        match (self.method, self.median_absolute_deviation_scaled) {
            (BaselineMethod::AlignedPreviousWindow, None)
            | (BaselineMethod::RollingMedianMad, Some(_)) => Ok(()),
            (BaselineMethod::AlignedPreviousWindow, Some(_)) => {
                Err("A single-window baseline cannot claim a rolling MAD".into())
            }
            (BaselineMethod::RollingMedianMad, None) => {
                Err("A rolling-median baseline must record its MAD".into())
            }
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AnomalyMethod {
    RelativeDelta,
    RobustMedianAbsoluteDeviation,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AnomalyThreshold {
    pub relative_delta_basis_points: u64,
    pub robust_z_milli: u64,
    pub noise_floor_scaled: u64,
    pub minimum_sample_size: u64,
}

impl AnomalyThreshold {
    pub fn validate(&self) -> Result<(), String> {
        if self.relative_delta_basis_points == 0
            || self.robust_z_milli == 0
            || self.minimum_sample_size == 0
        {
            return Err("Anomaly thresholds and minimum sample size must be positive".into());
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AnomalyClassification {
    WithinExpectedNoise,
    Improvement,
    Regression,
    Spike,
    Drop,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "basis", rename_all = "snake_case")]
pub enum CausationAssessment {
    Observation,
    CorrelationOnly,
    Causal {
        method: String,
        method_verified: bool,
    },
}

impl CausationAssessment {
    pub fn validate(&self) -> Result<(), String> {
        if let Self::Causal { method, .. } = self {
            validate_text("Causal analytics method", method)?;
        }
        Ok(())
    }

    pub fn validates_causal_language(&self) -> bool {
        matches!(
            self,
            Self::Causal {
                method_verified: true,
                ..
            }
        )
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AnomalyAssessment {
    pub classification: AnomalyClassification,
    pub method: AnomalyMethod,
    pub threshold: AnomalyThreshold,
    pub current: MetricValue,
    pub baseline: MetricValue,
    pub signed_delta_scaled: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relative_delta_basis_points: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub robust_z_milli: Option<u64>,
    pub confidence: AnalyticsConfidence,
    pub causation: CausationAssessment,
}

impl AnomalyAssessment {
    pub fn validate(&self) -> Result<(), String> {
        self.threshold.validate()?;
        self.current.validate()?;
        self.baseline.validate()?;
        self.confidence.validate()?;
        self.causation.validate()?;
        if self.current.scale_power != self.baseline.scale_power {
            return Err("Anomaly current and baseline values must use the same scale".into());
        }
        match self.method {
            AnomalyMethod::RelativeDelta if self.relative_delta_basis_points.is_none() => {
                Err("Relative anomaly assessment must record its relative delta".into())
            }
            AnomalyMethod::RobustMedianAbsoluteDeviation if self.robust_z_milli.is_none() => {
                Err("Robust anomaly assessment must record its robust z score".into())
            }
            _ => Ok(()),
        }
    }

    pub fn is_material(&self) -> bool {
        !matches!(
            self.classification,
            AnomalyClassification::WithinExpectedNoise
        )
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum AnalyticsEvaluationOutcome {
    AnomalyDetected,
    WithinExpectedNoise,
    InsufficientData { reason: String },
    SourceUnavailable { reason: String },
    DataLagging { reason: String },
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AnalyticsEvaluation {
    pub schema_version: u16,
    pub id: AnalyticsEvaluationId,
    pub query: AnalyticsQuery,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_snapshot_id: Option<AnalyticsSnapshotId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub baseline: Option<BaselineAssessment>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anomaly: Option<AnomalyAssessment>,
    pub outcome: AnalyticsEvaluationOutcome,
    pub evaluated_at_unix_ms: u64,
}

impl AnalyticsEvaluation {
    pub fn validate(&self) -> Result<(), String> {
        require_schema_version(self.schema_version)?;
        validate_identifier("Analytics evaluation id", self.id.as_str())?;
        self.query.validate()?;
        if self.evaluated_at_unix_ms == 0 {
            return Err("Analytics evaluations require a timestamp".into());
        }
        if let Some(baseline) = &self.baseline {
            baseline.validate()?;
            validate_baseline_alignment(&self.query, baseline)?;
        }
        if let Some(anomaly) = &self.anomaly {
            anomaly.validate()?;
            if self
                .baseline
                .as_ref()
                .is_none_or(|baseline| baseline.value != anomaly.baseline)
            {
                return Err(
                    "Analytics anomaly baseline must match its recorded baseline assessment".into(),
                );
            }
        }
        match &self.outcome {
            AnalyticsEvaluationOutcome::AnomalyDetected => {
                if self
                    .anomaly
                    .as_ref()
                    .is_none_or(|anomaly| !anomaly.is_material())
                {
                    return Err("Anomaly-detected evaluations require a material anomaly".into());
                }
            }
            AnalyticsEvaluationOutcome::WithinExpectedNoise => {
                if self.anomaly.as_ref().is_none_or(|anomaly| {
                    anomaly.classification != AnomalyClassification::WithinExpectedNoise
                }) {
                    return Err("Within-noise evaluations require a within-noise assessment".into());
                }
            }
            AnalyticsEvaluationOutcome::InsufficientData { reason }
            | AnalyticsEvaluationOutcome::SourceUnavailable { reason }
            | AnalyticsEvaluationOutcome::DataLagging { reason } => {
                validate_text("Analytics evaluation reason", reason)?;
                if self.anomaly.is_some() {
                    return Err("Unavailable analytics cannot claim an anomaly".into());
                }
            }
        }
        Ok(())
    }
}

fn validate_baseline_alignment(
    query: &AnalyticsQuery,
    baseline: &BaselineAssessment,
) -> Result<(), String> {
    let duration = query.window.duration_ms();
    let mut windows = baseline.exact_windows.clone();
    windows.sort_by_key(|window| Reverse(window.end_unix_ms));
    match query.baseline {
        BaselineStrategy::AlignedPreviousWindow => {
            if baseline.method != BaselineMethod::AlignedPreviousWindow
                || windows.as_slice() != [query.window.immediately_preceding()?]
            {
                return Err(
                    "Aligned analytics baseline must be the exact immediately preceding window"
                        .into(),
                );
            }
        }
        BaselineStrategy::RollingMedianMad {
            comparable_windows,
            minimum_windows,
        } => {
            if baseline.method != BaselineMethod::RollingMedianMad
                || windows.len() < usize::from(minimum_windows)
                || windows.len() > usize::from(comparable_windows)
            {
                return Err(
                    "Rolling analytics baseline does not meet its configured window bounds".into(),
                );
            }
            let mut required_end = query.window.start_unix_ms;
            for window in windows {
                let required_start = required_end.checked_sub(duration).ok_or_else(|| {
                    "Rolling analytics baseline underflowed Unix time".to_string()
                })?;
                if window.start_unix_ms != required_start || window.end_unix_ms != required_end {
                    return Err(
                        "Rolling analytics baseline windows must be exact and contiguous".into(),
                    );
                }
                required_end = required_start;
            }
        }
    }
    Ok(())
}

fn require_schema_version(version: u16) -> Result<(), String> {
    if version != ANALYTICS_SCHEMA_VERSION {
        return Err(format!(
            "Unsupported analytics schema version: {version}; expected {ANALYTICS_SCHEMA_VERSION}"
        ));
    }
    Ok(())
}

fn validate_identifier(label: &str, value: &str) -> Result<(), String> {
    if value.is_empty()
        || value.len() > MAX_IDENTIFIER_BYTES
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b':'))
    {
        return Err(format!(
            "{label} must be 1-{MAX_IDENTIFIER_BYTES} ASCII identifier characters"
        ));
    }
    Ok(())
}

fn validate_text(label: &str, value: &str) -> Result<(), String> {
    if value.trim().is_empty() {
        return Err(format!("{label} cannot be empty"));
    }
    if value.chars().count() > MAX_TEXT_CHARS {
        return Err(format!("{label} cannot exceed {MAX_TEXT_CHARS} characters"));
    }
    Ok(())
}

fn validate_dimensions(dimensions: &BTreeMap<String, String>) -> Result<(), String> {
    if dimensions.len() > MAX_ANALYTICS_DIMENSIONS {
        return Err(format!(
            "Analytics queries cannot contain more than {MAX_ANALYTICS_DIMENSIONS} dimensions"
        ));
    }
    for (key, value) in dimensions {
        validate_identifier("Analytics dimension key", key)?;
        validate_text("Analytics dimension value", value)?;
    }
    Ok(())
}

fn stable_hash(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf29ce484222325_u64;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

#[cfg(test)]
mod tests {
    use super::*;

    fn query() -> AnalyticsQuery {
        AnalyticsQuery {
            schema_version: ANALYTICS_SCHEMA_VERSION,
            id: AnalyticsQueryId::new("query-1").unwrap(),
            source_id: AnalyticsSourceId::new("local-runtime").unwrap(),
            metric: MetricDefinition {
                id: MetricId::new("goal-completion-rate").unwrap(),
                name: "Goal completion rate".into(),
                unit: MetricUnit::BasisPoints,
                aggregation: MetricAggregation::Rate,
                direction: MetricDirection::HigherIsBetter,
            },
            dimensions: BTreeMap::from([("application".into(), "eevee".into())]),
            window: ExactTimeWindow::new(2_000, 3_000).unwrap(),
            baseline: BaselineStrategy::AlignedPreviousWindow,
            minimum_sample_size: 2,
            issued_at_unix_ms: 3_100,
        }
    }

    #[test]
    fn exact_windows_produce_a_deterministic_aligned_predecessor() {
        let current = ExactTimeWindow::new(2_000, 3_000).unwrap();
        let previous = current.immediately_preceding().unwrap();
        assert_eq!(previous, ExactTimeWindow::new(1_000, 2_000).unwrap());
        assert!(previous.is_immediately_before(current));
    }

    #[test]
    fn query_fingerprint_covers_exact_period_and_dimensions() {
        let first = query();
        let mut changed_period = first.clone();
        changed_period.window = ExactTimeWindow::new(3_000, 4_000).unwrap();
        let mut changed_dimension = first.clone();
        changed_dimension
            .dimensions
            .insert("application".into(), "rankforge".into());

        assert_ne!(
            first.fingerprint().unwrap(),
            changed_period.fingerprint().unwrap()
        );
        assert_ne!(
            first.fingerprint().unwrap(),
            changed_dimension.fingerprint().unwrap()
        );
    }

    #[test]
    fn available_snapshot_requires_receipt_bound_to_exact_query() {
        let query = query();
        let mut snapshot = AnalyticsSnapshot {
            schema_version: ANALYTICS_SCHEMA_VERSION,
            id: AnalyticsSnapshotId::new("snapshot-1").unwrap(),
            receipt: Some(ProviderReceipt {
                schema_version: ANALYTICS_SCHEMA_VERSION,
                id: AnalyticsReceiptId::new("receipt-1").unwrap(),
                provider: AnalyticsProvider::LocalApplication,
                provider_request_id: "request-1".into(),
                provider_version: "v1".into(),
                query_fingerprint: "wrong-query".into(),
                response_digest: "sha256-deadbeef".into(),
                received_at_unix_ms: 3_200,
                data_through_unix_ms: 3_000,
                fixture: false,
            }),
            query,
            observation: Some(MetricObservation {
                value: MetricValue::integer(8_000),
                sample_size: 2,
                missing_samples: 0,
            }),
            availability: AnalyticsAvailability::Available,
            lag: AnalyticsLag::Current { lag_ms: 200 },
            confidence: AnalyticsConfidence {
                basis_points: 9_000,
                rationale: "Direct local counters".into(),
            },
            captured_at_unix_ms: 3_200,
        };
        assert!(
            snapshot
                .validate()
                .unwrap_err()
                .contains("exact analytics query")
        );
        snapshot.receipt.as_mut().unwrap().query_fingerprint =
            snapshot.query.fingerprint().unwrap();
        snapshot.validate().unwrap();
    }

    #[test]
    fn unavailable_snapshot_cannot_smuggle_an_observation() {
        let snapshot = AnalyticsSnapshot {
            schema_version: ANALYTICS_SCHEMA_VERSION,
            id: AnalyticsSnapshotId::new("snapshot-missing").unwrap(),
            query: query(),
            receipt: None,
            observation: Some(MetricObservation {
                value: MetricValue::integer(1),
                sample_size: 2,
                missing_samples: 0,
            }),
            availability: AnalyticsAvailability::MissingCredentials {
                credential: "youtube-oauth".into(),
            },
            lag: AnalyticsLag::Unknown,
            confidence: AnalyticsConfidence {
                basis_points: 0,
                rationale: "No provider data".into(),
            },
            captured_at_unix_ms: 3_200,
        };
        assert!(
            snapshot
                .validate()
                .unwrap_err()
                .contains("cannot include a trusted observation")
        );
    }
}
