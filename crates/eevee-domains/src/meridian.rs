use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DataAvailability {
    Measured,
    ConfirmedZero,
    Modeled,
    Unavailable,
    Missing,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct EvidenceValue {
    pub availability: DataAvailability,
    pub amount_micros: Option<i64>,
    pub currency: Option<String>,
    pub source_reference: Option<String>,
    pub observed_at_unix_ms: Option<u64>,
}

impl EvidenceValue {
    pub fn validate(&self) -> Result<(), String> {
        match self.availability {
            DataAvailability::Measured | DataAvailability::Modeled => {
                if self.amount_micros.is_none()
                    || self.currency.as_deref().is_none_or(str::is_empty)
                    || self.source_reference.as_deref().is_none_or(str::is_empty)
                {
                    return Err(
                        "Measured or modeled values require amount, currency, and source".into(),
                    );
                }
            }
            DataAvailability::ConfirmedZero => {
                if self.amount_micros != Some(0) || self.source_reference.is_none() {
                    return Err(
                        "Confirmed zero requires a zero amount and authoritative source".into(),
                    );
                }
            }
            DataAvailability::Unavailable | DataAvailability::Missing => {
                if self.amount_micros.is_some() {
                    return Err("Unavailable or missing data must not carry a numeric value".into());
                }
            }
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MeridianServiceHealth {
    Healthy,
    Degraded,
    Failing,
    Unknown,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct MeridianServiceState {
    pub id: String,
    pub health: MeridianServiceHealth,
    pub authoritative_receipt: Option<String>,
    pub checked_at_unix_ms: Option<u64>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MeridianIntegrationKind {
    Shopify,
    Meta,
    TikTok,
    Apple,
    Billing,
    Other,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct MeridianIntegrationState {
    pub id: String,
    pub kind: MeridianIntegrationKind,
    pub health: MeridianServiceHealth,
    pub last_success_at_unix_ms: Option<u64>,
    pub last_failure_code: Option<String>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CustomerCaseStatus {
    Open,
    Investigating,
    WaitingOnCustomer,
    Engineering,
    VerifiedResolved,
    Closed,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CustomerIssueClass {
    UserConfiguration,
    StaleData,
    IntegrationProblem,
    CalculationBug,
    DisplayBug,
    Unknown,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ResponseState {
    NotStarted,
    Drafted,
    Approved,
    Sent,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CustomerServiceCase {
    pub id: String,
    pub customer_reference: String,
    pub merchant_reference: String,
    pub issue: String,
    pub severity: u8,
    pub source_message_reference: String,
    #[serde(default)]
    pub account_values: BTreeMap<String, EvidenceValue>,
    #[serde(default)]
    pub log_references: BTreeSet<String>,
    #[serde(default)]
    pub code_references: BTreeSet<String>,
    #[serde(default)]
    pub hypotheses: Vec<String>,
    pub classification: CustomerIssueClass,
    pub status: CustomerCaseStatus,
    pub response_state: ResponseState,
    pub response_draft: Option<String>,
    pub send_operation_id: Option<String>,
    pub linked_goal_id: Option<String>,
    pub independent_verification_id: Option<String>,
    pub created_at_unix_ms: u64,
    pub updated_at_unix_ms: u64,
}

impl CustomerServiceCase {
    pub fn validate(&self) -> Result<(), String> {
        validate_id(&self.id)?;
        if self.issue.trim().is_empty() || self.issue.len() > 8_000 {
            return Err("Customer issue must be present".into());
        }
        if self.severity > 5 {
            return Err("Customer-case severity must be 0-5".into());
        }
        for value in self.account_values.values() {
            value.validate()?;
        }
        if matches!(
            self.status,
            CustomerCaseStatus::VerifiedResolved | CustomerCaseStatus::Closed
        ) && self.independent_verification_id.is_none()
        {
            return Err("Resolved customer cases require independent verification".into());
        }
        if self.response_state == ResponseState::Sent && self.send_operation_id.is_none() {
            return Err("Sent customer responses require an idempotent operation id".into());
        }
        Ok(())
    }

    pub fn draft_response(&mut self, draft: String, now_unix_ms: u64) -> Result<(), String> {
        if draft.trim().is_empty() {
            return Err("Customer response draft must not be empty".into());
        }
        self.response_draft = Some(draft);
        self.response_state = ResponseState::Drafted;
        self.updated_at_unix_ms = now_unix_ms;
        Ok(())
    }

    pub fn mark_response_sent(
        &mut self,
        operation_id: String,
        approval_id: Option<&str>,
        now_unix_ms: u64,
    ) -> Result<(), String> {
        validate_id(&operation_id)?;
        if approval_id.is_none() || self.response_state != ResponseState::Approved {
            return Err("Customer responses cannot be sent without explicit approval".into());
        }
        self.response_state = ResponseState::Sent;
        self.send_operation_id = Some(operation_id);
        self.updated_at_unix_ms = now_unix_ms;
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MeridianSignalKind {
    FailedRequestRate,
    IntegrationFailure,
    QueueBacklog,
    Latency,
    FailedWebhook,
    DatabaseFailure,
    DeploymentFailure,
    MerchantAnomaly,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct MeridianSignal {
    pub id: String,
    pub kind: MeridianSignalKind,
    pub measured_milli: u64,
    pub threshold_milli: u64,
    pub evidence_reference: String,
    pub occurred_at_unix_ms: u64,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum IncidentStatus {
    Open,
    Diagnosing,
    Mitigated,
    VerifiedResolved,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct MeridianIncident {
    pub id: String,
    pub signal_ids: BTreeSet<String>,
    pub status: IncidentStatus,
    pub diagnosis: Option<String>,
    pub repair_goal_id: Option<String>,
    pub verification_id: Option<String>,
    pub created_at_unix_ms: u64,
    pub updated_at_unix_ms: u64,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct MeridianWorkspace {
    #[serde(default)]
    pub services: BTreeMap<String, MeridianServiceState>,
    #[serde(default)]
    pub integrations: BTreeMap<String, MeridianIntegrationState>,
    #[serde(default)]
    pub customer_cases: BTreeMap<String, CustomerServiceCase>,
    #[serde(default)]
    pub signals: BTreeMap<String, MeridianSignal>,
    #[serde(default)]
    pub incidents: BTreeMap<String, MeridianIncident>,
    #[serde(default)]
    pub engineering_goal_ids: BTreeSet<String>,
    pub recent_deploy_reference: Option<String>,
    pub updated_at_unix_ms: u64,
}

impl MeridianWorkspace {
    pub fn ingest_signal(&mut self, signal: MeridianSignal) -> Result<Option<String>, String> {
        validate_id(&signal.id)?;
        if signal.evidence_reference.trim().is_empty() {
            return Err("Meridian signal requires evidence".into());
        }
        let material = signal.measured_milli >= signal.threshold_milli;
        let now = signal.occurred_at_unix_ms;
        let signal_id = signal.id.clone();
        if self.signals.insert(signal.id.clone(), signal).is_some() {
            return Err("Meridian signal already exists".into());
        }
        self.updated_at_unix_ms = self.updated_at_unix_ms.max(now);
        if !material {
            return Ok(None);
        }
        let incident_id = format!("incident:{signal_id}");
        self.incidents.insert(
            incident_id.clone(),
            MeridianIncident {
                id: incident_id.clone(),
                signal_ids: BTreeSet::from([signal_id]),
                status: IncidentStatus::Open,
                diagnosis: None,
                repair_goal_id: None,
                verification_id: None,
                created_at_unix_ms: now,
                updated_at_unix_ms: now,
            },
        );
        Ok(Some(incident_id))
    }

    pub fn verify_incident_resolved(
        &mut self,
        incident_id: &str,
        verification_id: String,
        now_unix_ms: u64,
    ) -> Result<(), String> {
        validate_id(&verification_id)?;
        let incident = self
            .incidents
            .get_mut(incident_id)
            .ok_or_else(|| "Unknown Meridian incident".to_string())?;
        incident.status = IncidentStatus::VerifiedResolved;
        incident.verification_id = Some(verification_id);
        incident.updated_at_unix_ms = now_unix_ms;
        self.updated_at_unix_ms = self.updated_at_unix_ms.max(now_unix_ms);
        Ok(())
    }

    pub fn validate(&self) -> Result<(), String> {
        for case in self.customer_cases.values() {
            case.validate()?;
        }
        if self.incidents.values().any(|incident| {
            incident.status == IncidentStatus::VerifiedResolved
                && incident.verification_id.is_none()
        }) {
            return Err("Resolved Meridian incident lacks verification".into());
        }
        Ok(())
    }
}

pub fn classify_profit_discrepancy(
    shopify: &EvidenceValue,
    meridian: &EvidenceValue,
    data_fresh: bool,
    integration_healthy: bool,
    calculation_reproduces: bool,
    display_matches_calculation: bool,
) -> Result<CustomerIssueClass, String> {
    shopify.validate()?;
    meridian.validate()?;
    if matches!(
        shopify.availability,
        DataAvailability::Missing | DataAvailability::Unavailable
    ) || matches!(
        meridian.availability,
        DataAvailability::Missing | DataAvailability::Unavailable
    ) {
        return Ok(CustomerIssueClass::Unknown);
    }
    if !data_fresh {
        return Ok(CustomerIssueClass::StaleData);
    }
    if !integration_healthy {
        return Ok(CustomerIssueClass::IntegrationProblem);
    }
    if !calculation_reproduces {
        return Ok(CustomerIssueClass::CalculationBug);
    }
    if !display_matches_calculation {
        return Ok(CustomerIssueClass::DisplayBug);
    }
    Ok(CustomerIssueClass::UserConfiguration)
}

fn validate_id(value: &str) -> Result<(), String> {
    if value.is_empty()
        || value.len() > 180
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_' | b':'))
    {
        return Err("Meridian id must be a 1-180 character identifier".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_commerce_input_is_never_assumed_to_be_zero() {
        let missing = EvidenceValue {
            availability: DataAvailability::Missing,
            amount_micros: None,
            currency: None,
            source_reference: None,
            observed_at_unix_ms: None,
        };
        let zero = EvidenceValue {
            availability: DataAvailability::ConfirmedZero,
            amount_micros: Some(0),
            currency: Some("USD".into()),
            source_reference: Some("shopify:order:1".into()),
            observed_at_unix_ms: Some(1),
        };
        missing.validate().unwrap();
        zero.validate().unwrap();
        assert_ne!(missing, zero);
        assert_eq!(
            classify_profit_discrepancy(&missing, &zero, true, true, true, true).unwrap(),
            CustomerIssueClass::Unknown
        );
    }

    #[test]
    fn customer_response_is_drafted_but_not_sent_without_approval() {
        let mut case = CustomerServiceCase {
            id: "case-1".into(),
            customer_reference: "customer".into(),
            merchant_reference: "merchant".into(),
            issue: "Profit differs".into(),
            severity: 2,
            source_message_reference: "email-1".into(),
            account_values: BTreeMap::new(),
            log_references: BTreeSet::new(),
            code_references: BTreeSet::new(),
            hypotheses: Vec::new(),
            classification: CustomerIssueClass::Unknown,
            status: CustomerCaseStatus::Investigating,
            response_state: ResponseState::NotStarted,
            response_draft: None,
            send_operation_id: None,
            linked_goal_id: None,
            independent_verification_id: None,
            created_at_unix_ms: 1,
            updated_at_unix_ms: 1,
        };
        case.draft_response("We found the discrepancy.".into(), 2)
            .unwrap();
        assert!(case.mark_response_sent("send-1".into(), None, 3).is_err());
        assert_eq!(case.response_state, ResponseState::Drafted);
    }

    #[test]
    fn deterministic_threshold_creates_incident() {
        let mut workspace = MeridianWorkspace::default();
        let below = workspace
            .ingest_signal(MeridianSignal {
                id: "signal-1".into(),
                kind: MeridianSignalKind::QueueBacklog,
                measured_milli: 9,
                threshold_milli: 10,
                evidence_reference: "metric:q".into(),
                occurred_at_unix_ms: 1,
            })
            .unwrap();
        assert_eq!(below, None);
        let incident = workspace
            .ingest_signal(MeridianSignal {
                id: "signal-2".into(),
                kind: MeridianSignalKind::QueueBacklog,
                measured_milli: 11,
                threshold_milli: 10,
                evidence_reference: "metric:q".into(),
                occurred_at_unix_ms: 2,
            })
            .unwrap();
        assert_eq!(incident.as_deref(), Some("incident:signal-2"));
    }
}
