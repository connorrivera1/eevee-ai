use serde::{Deserialize, Serialize};

use crate::operations::AgentReport;
use crate::policy::RiskClass;
use crate::tools::{ToolCall, ToolResult};

#[derive(Clone, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
pub struct AgentId(pub String);

impl AgentId {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for AgentId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentState {
    Starting,
    Running,
    WaitingForApproval,
    WaitingForTool,
    Completed,
    Failed,
    Cancelled,
}

impl AgentState {
    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Completed | Self::Failed | Self::Cancelled)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Starting => "starting",
            Self::Running => "running",
            Self::WaitingForApproval => "waiting for approval",
            Self::WaitingForTool => "waiting for tool",
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct AgentTaskSpec {
    pub agent: AgentId,
    pub task_id: String,
    pub objective: String,
    pub correlation_id: String,
}

/// Provider-neutral request for a single worker-runtime execution.
///
/// The orchestration layer owns these identifiers. Worker runtimes must use
/// `idempotency_key` to reject duplicate active execution and must reject a
/// request whose `delegation_depth` exceeds `max_delegation_depth`.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
pub struct AgentTaskRequest {
    pub task_id: String,
    pub agent: AgentId,
    pub objective: String,
    pub context: Option<String>,
    pub workspace: Option<String>,
    pub timeout_seconds: Option<u64>,
    pub requires_approval: bool,
    pub correlation_id: String,
    pub idempotency_key: String,
    pub parent_task_id: Option<String>,
    pub delegation_depth: u8,
    pub max_delegation_depth: u8,
}

impl AgentTaskRequest {
    /// Returns whether this request is within its caller-provided delegation
    /// limit. Runtime adapters still need to enforce this before execution.
    pub fn delegation_is_allowed(&self) -> bool {
        self.delegation_depth <= self.max_delegation_depth
    }
}

/// Terminal outcome of a worker-runtime execution.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentTaskStatus {
    Completed,
    Blocked,
    Failed,
    Cancelled,
    TimedOut,
}

impl AgentTaskStatus {
    pub fn is_success(self) -> bool {
        matches!(self, Self::Completed)
    }
}

/// Provider-neutral, bounded result returned by a worker runtime.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
pub struct AgentTaskResult {
    pub task_id: String,
    pub agent: AgentId,
    pub status: AgentTaskStatus,
    pub summary: Option<String>,
    pub output: Option<String>,
    #[serde(default)]
    pub artifacts: Vec<String>,
    pub error: Option<String>,
    pub started_at_unix_ms: u128,
    pub completed_at_unix_ms: Option<u128>,
    pub exit_code: Option<i32>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum TranscriptRole {
    Agent,
    Tool,
    System,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[allow(clippy::large_enum_variant)]
pub enum AgentEvent {
    Heartbeat {
        sequence: u64,
    },
    Progress {
        percent: Option<u8>,
        current_step: String,
    },
    StateChanged {
        state: AgentState,
    },
    Transcript {
        role: TranscriptRole,
        content: String,
    },
    ToolCallStarted {
        call: ToolCall,
        risk: RiskClass,
    },
    ToolCallFinished {
        result: ToolResult,
    },
    ApprovalNeeded {
        capability: String,
        scope: String,
        summary: String,
    },
    DelegationRequested {
        to_capability: String,
        objective: String,
    },
    ReportRecorded {
        report: AgentReport,
    },
    Completed {
        summary: String,
    },
    Failed {
        error: String,
    },
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn terminal_states_are_explicit() {
        assert!(AgentState::Completed.is_terminal());
        assert!(AgentState::Failed.is_terminal());
        assert!(AgentState::Cancelled.is_terminal());
        assert!(!AgentState::Running.is_terminal());
    }

    #[test]
    fn task_request_preserves_execution_safety_metadata() {
        let request = AgentTaskRequest {
            task_id: "task-1".into(),
            agent: AgentId("eevee-connectivity".into()),
            objective: "Return the fixed connectivity response".into(),
            context: Some("No tools are permitted".into()),
            workspace: Some("/tmp/eevee-connectivity".into()),
            timeout_seconds: Some(30),
            requires_approval: false,
            correlation_id: "corr-1".into(),
            idempotency_key: "connectivity-1".into(),
            parent_task_id: Some("task-parent".into()),
            delegation_depth: 1,
            max_delegation_depth: 1,
        };

        assert!(request.delegation_is_allowed());
        assert_eq!(
            serde_json::to_value(&request).expect("request should serialize"),
            json!({
                "task_id": "task-1",
                "agent": "eevee-connectivity",
                "objective": "Return the fixed connectivity response",
                "context": "No tools are permitted",
                "workspace": "/tmp/eevee-connectivity",
                "timeout_seconds": 30,
                "requires_approval": false,
                "correlation_id": "corr-1",
                "idempotency_key": "connectivity-1",
                "parent_task_id": "task-parent",
                "delegation_depth": 1,
                "max_delegation_depth": 1,
            })
        );
    }

    #[test]
    fn task_request_exposes_recursive_delegation_limit() {
        let request = AgentTaskRequest {
            task_id: "task-2".into(),
            agent: AgentId("eevee-connectivity".into()),
            objective: "Do not execute".into(),
            context: None,
            workspace: None,
            timeout_seconds: None,
            requires_approval: false,
            correlation_id: "corr-2".into(),
            idempotency_key: "connectivity-2".into(),
            parent_task_id: Some("task-1".into()),
            delegation_depth: 2,
            max_delegation_depth: 1,
        };

        assert!(!request.delegation_is_allowed());
    }

    #[test]
    fn task_status_serializes_with_explicit_timeout_and_cancellation_states() {
        assert_eq!(
            serde_json::to_value(AgentTaskStatus::Completed).unwrap(),
            json!("completed")
        );
        assert_eq!(
            serde_json::to_value(AgentTaskStatus::Cancelled).unwrap(),
            json!("cancelled")
        );
        assert_eq!(
            serde_json::to_value(AgentTaskStatus::TimedOut).unwrap(),
            json!("timed_out")
        );
        assert!(AgentTaskStatus::Completed.is_success());
        assert!(!AgentTaskStatus::Blocked.is_success());
    }

    #[test]
    fn task_result_round_trips_without_provider_specific_fields() {
        let result = AgentTaskResult {
            task_id: "task-1".into(),
            agent: AgentId("eevee-connectivity".into()),
            status: AgentTaskStatus::Completed,
            summary: Some("Hermes connectivity verified".into()),
            output: Some(r#"{"connected":true}"#.into()),
            artifacts: Vec::new(),
            error: None,
            started_at_unix_ms: 10,
            completed_at_unix_ms: Some(20),
            exit_code: Some(0),
        };

        let encoded = serde_json::to_string(&result).expect("result should serialize");
        let decoded: AgentTaskResult =
            serde_json::from_str(&encoded).expect("result should deserialize");

        assert_eq!(decoded, result);
    }

    #[test]
    fn task_contracts_reject_unknown_fields() {
        let request = json!({
            "task_id": "task-1",
            "agent": "eevee-connectivity",
            "objective": "connect",
            "context": null,
            "workspace": null,
            "timeout_seconds": 30,
            "requires_approval": false,
            "correlation_id": "corr-1",
            "idempotency_key": "connectivity-1",
            "parent_task_id": null,
            "delegation_depth": 0,
            "max_delegation_depth": 0,
            "provider_model": "not-allowed"
        });

        assert!(serde_json::from_value::<AgentTaskRequest>(request).is_err());
    }
}
