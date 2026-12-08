use serde::{Deserialize, Serialize};
use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static NEXT_EVENT_ID: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct EventEnvelope {
    pub id: EventId,
    pub metadata: EventMetadata,
    pub payload: EventPayload,
}

impl EventEnvelope {
    pub fn new(
        payload: EventPayload,
        actor: impl Into<String>,
        source: impl Into<String>,
        correlation_id: CorrelationId,
    ) -> Self {
        Self {
            id: EventId::next(),
            metadata: EventMetadata {
                version: 1,
                occurred_at_unix_ms: now_unix_ms(),
                actor: actor.into(),
                source: source.into(),
                correlation_id,
                causation_id: None,
            },
            payload,
        }
    }

    pub fn class(&self) -> EventClass {
        self.payload.class()
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum EventClass {
    Domain,
    Projection,
    Audit,
    Ephemeral,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum EventPayload {
    Domain(DomainEvent),
    Projection(ProjectionEvent),
    Audit(AuditEvent),
    Ephemeral(EphemeralEvent),
}

impl EventPayload {
    pub fn class(&self) -> EventClass {
        match self {
            Self::Domain(_) => EventClass::Domain,
            Self::Projection(_) => EventClass::Projection,
            Self::Audit(_) => EventClass::Audit,
            Self::Ephemeral(_) => EventClass::Ephemeral,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum DomainEvent {
    RuntimeStarted,
    RuntimeShutdownRequested,
    RuntimeTestEventRequested {
        task_id: String,
    },
    RuntimeTestEventAccepted {
        task_id: String,
        summary: String,
    },
    KernelStarted,
    TaskStarted {
        task_id: String,
        title: String,
    },
    TaskCompleted {
        task_id: String,
    },
    GoalCreated {
        goal_id: String,
        objective: String,
    },
    GoalStatusChanged {
        goal_id: String,
        status: String,
    },
    GoalStepStarted {
        goal_id: String,
        step_id: String,
        tool_id: String,
    },
    GoalStepCompleted {
        goal_id: String,
        step_id: String,
    },
    GoalBlocked {
        goal_id: String,
        blocker: String,
    },
    GoalCancelled {
        goal_id: String,
    },
    GoalEvidenceRecorded {
        goal_id: String,
        step_id: String,
        evidence_id: String,
        verified: bool,
    },
    RecommendationEvaluated {
        evaluation_id: String,
        status: String,
        surfaced_count: usize,
        rejected_count: usize,
    },
    RecommendationStatusChanged {
        recommendation_id: String,
        status: String,
    },
    RecommendationExecutionLinked {
        recommendation_id: String,
        goal_id: String,
    },
    RecommendationDeduplicated {
        semantic_identity: String,
        material_identity: String,
    },
    AnalyticsSnapshotRecorded {
        snapshot_id: String,
        source_id: String,
        availability: String,
    },
    AnalyticsEvaluationCompleted {
        evaluation_id: String,
        outcome: String,
        material_anomaly: bool,
    },
    MemorySettingsChanged {
        memory_enabled: bool,
        learning_enabled: bool,
    },
    MemoryRecordChanged {
        memory_id: String,
        action: String,
        lifecycle: String,
        revision: u32,
    },
    ScheduleCreated {
        schedule_id: String,
        goal_id: String,
        automatic: bool,
    },
    ScheduleCancelled {
        schedule_id: String,
    },
    SchedulerTickCompleted {
        created_jobs: usize,
        skipped_occurrences: u64,
        next_wake_at_unix_ms: Option<u64>,
    },
    ScheduledJobStatusChanged {
        schedule_id: String,
        job_id: String,
        status: String,
    },
    AgentExecutionStatusChanged {
        execution_id: String,
        goal_id: String,
        step_id: String,
        worker_id: String,
        status: String,
    },
    AgentExecutionRecoveryDecided {
        execution_id: String,
        disposition: String,
        status: String,
    },
    ApprovalRequested {
        approval_id: String,
        summary: String,
    },
    ApprovalResolved {
        approval_id: String,
        decision: String,
    },
    LocalCommandReceived {
        command: String,
    },
    PlannerResponseReceived {
        provider: String,
    },
    RuntimeHistoryClearRequested,
    // ---- Hermes agent lifecycle (source is stamped "agent:{id}") ----
    AgentTaskDispatched {
        agent_id: String,
        task_id: String,
        objective: String,
    },
    AgentStateChanged {
        agent_id: String,
        task_id: String,
        state: String,
    },
    AgentTranscriptRecorded {
        agent_id: String,
        task_id: String,
        role: String,
        content: String,
    },
    AgentToolCallStarted {
        agent_id: String,
        task_id: String,
        tool: String,
        arguments_json: String,
    },
    AgentToolCallFinished {
        agent_id: String,
        task_id: String,
        content: String,
        is_error: bool,
    },
    AgentTaskCompleted {
        agent_id: String,
        task_id: String,
        summary: String,
    },
    AgentTaskFailed {
        agent_id: String,
        task_id: String,
        error: String,
    },
    /// A reminder was actually said to the owner.
    ///
    /// Durable because the failure mode of a reminder is silence, and silence
    /// looks identical whether it fired and he missed it or it never fired at
    /// all. The trail has to be able to tell him which.
    ReminderDelivered {
        reminder_id: String,
        text: String,
    },
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum ProjectionEvent {
    MissionControlUpdated,
    RuntimeHealthChanged { status: String },
    KernelHealthChanged { status: String },
    RuntimeEventProofChanged { summary: String },
    ActiveWorkChanged,
    PendingApprovalsChanged,
    SchedulingChanged,
    AgentExecutionsChanged,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum AuditEvent {
    RuntimeBootRecorded,
    AgentRuntimeExecutionStarted {
        task_id: String,
        agent_id: String,
    },
    AgentRuntimeExecutionFinished {
        task_id: String,
        agent_id: String,
        status: String,
        exit_code: Option<i32>,
    },
    RuntimeTestEventAuthorized {
        task_id: String,
        actor: String,
    },
    CapabilityRequested {
        approval_id: String,
        capability: String,
        scope: String,
    },
    CapabilityApproved {
        approval_id: String,
    },
    CapabilityDenied {
        approval_id: String,
    },
    GoalToolPrepared {
        goal_id: String,
        step_id: String,
        invocation_id: String,
        tool_id: String,
        action_digest: String,
    },
    GoalToolFinished {
        goal_id: String,
        step_id: String,
        invocation_id: String,
        status: String,
        evidence_id: Option<String>,
    },
    GoalVerificationRecorded {
        goal_id: String,
        step_id: String,
        evidence_id: String,
        verified: bool,
    },
    GoalRecoveryDecision {
        goal_id: String,
        disposition: String,
    },
    RecommendationEvidenceAccepted {
        recommendation_id: String,
        evidence_count: usize,
        material_identity: String,
    },
    RecommendationActionBound {
        recommendation_id: String,
        tool_id: String,
        action_digest: String,
        requires_approval: bool,
    },
    AnalyticsProviderReceiptRecorded {
        receipt_id: String,
        provider: String,
        query_fingerprint: String,
        response_digest: String,
        fixture: bool,
    },
    AnalyticsAnomalyBound {
        evaluation_id: String,
        recommendation_id: String,
        method: String,
    },
    MemoryMutationRecorded {
        memory_id: String,
        action: String,
        lifecycle: String,
        revision: u32,
    },
    ScheduledActionBound {
        schedule_id: String,
        job_id: Option<String>,
        goal_id: String,
        tool_id: String,
        action_digest: String,
        requires_approval: bool,
    },
    ScheduledAttemptRecorded {
        schedule_id: String,
        job_id: String,
        attempt_id: String,
        status: String,
        evidence_count: usize,
    },
    ScheduleRecoveryDecision {
        schedule_id: String,
        job_id: String,
        disposition: String,
    },
    AgentExecutionMetadataRecorded {
        execution_id: String,
        task_id: String,
        goal_id: String,
        step_id: String,
        worker_id: String,
        worker_version: String,
        status: String,
        attempt_count: usize,
        verified_evidence_count: usize,
        failure_code: Option<String>,
        blocker_code: Option<String>,
        event_code: String,
    },
    BoundApprovalRecorded {
        approval_id: String,
        goal_id: String,
        action_digest: String,
        expires_at_unix_ms: u64,
    },
    BoundApprovalConsumed {
        approval_id: String,
        goal_id: String,
        evidence_id: Option<String>,
    },
    ProjectHealthResourceRevealAttempted {
        resource_id: String,
        outcome: String,
        exact_selection_verified: bool,
        detail: String,
    },
    PrivilegedActionDenied {
        reason: String,
    },
    RuntimeHistoryCleared {
        actor: String,
    },
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum EphemeralEvent {
    RuntimeHeartbeat { status: String },
    RuntimeTestEventNotification { summary: String },
    LocalCommandResponse { summary: String },
    PlannerResponseProjected { summary: String },
    MissionControlClientConnected,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct EventMetadata {
    pub version: u16,
    pub occurred_at_unix_ms: u128,
    pub actor: String,
    pub source: String,
    pub correlation_id: CorrelationId,
    pub causation_id: Option<EventId>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
pub struct EventId(u64);

impl EventId {
    fn next() -> Self {
        Self(NEXT_EVENT_ID.fetch_add(1, Ordering::Relaxed))
    }
}

impl fmt::Display for EventId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "evt-{}", self.0)
    }
}

#[derive(Clone, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
pub struct CorrelationId(String);

impl CorrelationId {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for CorrelationId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

fn now_unix_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::AuditEvent;

    #[test]
    fn agent_runtime_audit_variants_contain_only_sanitized_execution_metadata() {
        let started = AuditEvent::AgentRuntimeExecutionStarted {
            task_id: "task-1".into(),
            agent_id: "eevee-connectivity".into(),
        };
        let finished = AuditEvent::AgentRuntimeExecutionFinished {
            task_id: "task-1".into(),
            agent_id: "eevee-connectivity".into(),
            status: "completed".into(),
            exit_code: Some(0),
        };

        let AuditEvent::AgentRuntimeExecutionStarted { task_id, agent_id } = started else {
            panic!("expected an execution-started audit event");
        };
        assert_eq!(task_id, "task-1");
        assert_eq!(agent_id, "eevee-connectivity");

        let AuditEvent::AgentRuntimeExecutionFinished {
            task_id,
            agent_id,
            status,
            exit_code,
        } = finished
        else {
            panic!("expected an execution-finished audit event");
        };
        assert_eq!(task_id, "task-1");
        assert_eq!(agent_id, "eevee-connectivity");
        assert_eq!(status, "completed");
        assert_eq!(exit_code, Some(0));
    }

    #[test]
    fn scheduled_action_audit_contains_metadata_without_typed_input() {
        let event = AuditEvent::ScheduledActionBound {
            schedule_id: "schedule-1".into(),
            job_id: Some("job-1".into()),
            goal_id: "goal-1".into(),
            tool_id: "eevee.runtime.inspect".into(),
            action_digest: "digest-1".into(),
            requires_approval: false,
        };
        let debug = format!("{event:?}");
        assert!(debug.contains("schedule-1"));
        assert!(debug.contains("digest-1"));
        assert!(!debug.contains("typed_input"));
        assert!(!debug.contains("exact_scope"));
    }

    #[test]
    fn agent_execution_events_contain_metadata_without_worker_input_or_output() {
        let event = AuditEvent::AgentExecutionMetadataRecorded {
            execution_id: "execution-1".into(),
            task_id: "task-1".into(),
            goal_id: "goal-1".into(),
            step_id: "step-1".into(),
            worker_id: "eevee.worker.registered-tool-executor".into(),
            worker_version: "1.0.0".into(),
            status: "completed".into(),
            attempt_count: 1,
            verified_evidence_count: 1,
            failure_code: None,
            blocker_code: None,
            event_code: "verification_completed".into(),
        };
        let serialized = serde_json::to_string(&event).unwrap();
        assert!(serialized.contains("execution-1"));
        assert!(serialized.contains("verification_completed"));
        for forbidden in [
            "typed_input",
            "worker_output",
            "provider_payload",
            "context_references",
            "objective",
        ] {
            assert!(!serialized.contains(forbidden));
        }
    }
}
