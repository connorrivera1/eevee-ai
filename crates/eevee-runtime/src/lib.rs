pub mod agent_execution;
mod agent_execution_coordinator;
pub mod ambient_reasoning;
pub mod analytics;
mod analytics_coordinator;
pub mod app_drive;
mod application_state;
mod approval_adapters;
mod briefing;
pub mod calendar;
pub mod capability_executor;
pub mod cognitive_demands;
pub mod composed_surface;
pub mod computer_session;
mod conversation;
pub mod core_files;
pub mod core_registry;
mod core_router;
pub mod deputy;
pub mod domains;
pub mod email_awareness;
pub mod engineer;
pub mod follow_up;
mod goal_coordinator;
mod goals;
pub mod inbox;
pub mod initiative;
pub mod machine_access;
pub mod machine_watch;
pub mod media;
mod memory;
mod memory_coordinator;
pub mod messaging;
pub mod morning_brief;
mod narration;
pub mod obsidian_watcher;
pub mod patterns;
pub mod places;
mod planner_memory;
pub mod presence;
pub mod project_creation;
mod prompt;
mod recommendation_coordinator;
pub mod recommendations;
pub mod relaunch;
pub mod reminders;
pub mod roster;
pub mod runtime_facts;
mod scheduling;
mod scheduling_coordinator;
pub mod screen_activity;
pub mod screen_context;
pub mod self_care;
pub mod skills;
mod supervision;
mod system_status;
mod tool_activity;
mod tool_executors;
mod tool_registry;
pub mod ui_control;
pub mod vault;
pub mod verification;
pub mod vision;
pub mod voice_corpus;
pub mod voice_guard;
pub mod voiceprint;
pub mod weather;
pub mod work_session;
pub mod work_watch;

pub use agent_execution::*;
pub use agent_execution_coordinator::*;
pub use analytics::*;
pub use analytics_coordinator::*;
pub use application_state::{
    ApplicationStateSnapshot, EeveeApplicationState, EeveeStateEvent, EeveeStateMachine,
    InvalidStateTransition,
};
pub use approval_adapters::*;
pub use briefing::*;
pub mod presentation_actions;
pub use conversation::*;
pub use core_router::*;
pub use goal_coordinator::*;
pub use goals::*;
pub use machine_access::*;
pub use memory::*;
pub use memory_coordinator::*;
pub use narration::*;
pub use planner_memory::*;
pub use prompt::*;
pub use recommendations::*;
pub use scheduling::*;
pub use scheduling_coordinator::*;
pub use supervision::*;
pub use system_status::*;
pub use tool_activity::*;
pub use tool_executors::*;
pub use tool_registry::*;

pub use eevee_domains;
pub use eevee_events::CorrelationId;
use eevee_events::{
    AuditEvent, DomainEvent, EphemeralEvent, EventClass, EventEnvelope, EventPayload,
    ProjectionEvent,
};
use eevee_kernel::{ApprovalStatus, CapabilityRequest, Kernel, KernelStatus, PendingApproval};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::time::{SystemTime, UNIX_EPOCH};

pub const MAX_AGENT_EXECUTION_UI_PROJECTIONS: usize = 32;

/// How many conversation entries are replayed — into the UI log, and into
/// `ConversationContext::conversation_history`.
///
/// Two entries per exchange, so twenty turns: roughly one evening. It was a
/// bare literal, which made it look like a retention policy. It is not one.
/// It bounds *replay*; [`ConversationArchive`] bounds what is *kept*, and the
/// two numbers are unrelated.
pub const REPLAYED_CONVERSATION_ENTRIES: usize = 40;

/// The provenance actor every memory captured from conversation carries.
///
/// One string in one place, because supersession is restricted to records
/// bearing it: a mismatch here would let a spoken correction retire an agent's
/// verified procedure, which is the one thing supersession must never do.
pub const OWNER_CAPTURE_ACTOR: &str = "owner_conversation_capture";

/// How much of the smaller statement the shared terms must account for before
/// one owner capture is allowed to retire another.
///
/// A *count* cannot separate these two, because both share exactly one term:
///
/// * "I prefer Celsius for temperature" → "Actually, I prefer Fahrenheit for
///   temperature" — shares `temperature`, and is a real correction.
/// * "the alarm code for the office is 4417" → "I changed my mind about the
///   office chairs" — shares `office`, and retiring the first would delete the
///   alarm code from every retrieval path.
///
/// The *proportion* separates them cleanly. In the first, one shared term is
/// half of each two-term statement; in the second it is a quarter of four. So
/// the requirement is that the overlap covers at least half of whichever
/// statement is shorter.
///
/// Erring toward not-superseding is deliberate. Failing to supersede leaves a
/// stale record beside a fresh one — visible, and the owner can say so.
/// Superseding wrongly deletes something true and says nothing; he finds out
/// by asking a question Eevee can no longer answer.
const SUPERSEDE_OVERLAP_NUMERATOR: usize = 1;
const SUPERSEDE_OVERLAP_DENOMINATOR: usize = 2;

/// True when `overlap` is a large enough share of the smaller term set.
fn supersede_link_is_strong_enough(overlap: usize, replacement: usize, prior: usize) -> bool {
    if overlap == 0 {
        return false;
    }
    let smaller = replacement.min(prior).max(1);
    overlap * SUPERSEDE_OVERLAP_DENOMINATOR >= smaller * SUPERSEDE_OVERLAP_NUMERATOR
}

/// Ceiling on what one model-initiated recall may return, per array.
///
/// The same order as `MemoryService`'s own retrieval ceiling. Recall competes
/// for the turn's context budget with facts the turn actually needs, and a
/// model that asks a vague question should get a bounded answer rather than
/// the store.
pub const MODEL_RECALL_MAX_RESULTS: usize = 20;

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub enum RuntimeStatus {
    Starting,
    Ready,
    Degraded(String),
    Stopping,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub enum EventSystemStatus {
    Ready,
    Degraded(String),
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub enum TaskStatus {
    Running,
    WaitingForApproval,
    Completed,
    Blocked,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub struct ActiveTask {
    pub id: String,
    pub title: String,
    pub status: TaskStatus,
    pub current_step: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub struct SessionReportSummary {
    pub id: String,
    pub title: String,
    pub status: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub struct ActivityEntry {
    pub id: String,
    pub title: String,
    pub detail: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub struct ConversationEntry {
    pub id: String,
    pub speaker: String,
    pub message: String,
    pub entry_type: ConversationEntryType,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ConversationEntryType {
    User,
    System,
    AdvisoryResponse,
    SuggestedAction,
    Clarification,
    Blocked,
    FutureAgentTask,
    AgentTranscript,
    AgentResult,
    AgentProgress,
    /// Something Eevee said on her way to an answer, before reaching for a tool.
    ///
    /// The owner, 2026-08-07: "she keeps preparing a response, deletes it,
    /// prepares a response, deletes it again" and "everything that she says
    /// ... needs to show up in this conversation log, no exceptions". Those are
    /// the same defect seen from two sides. A turn arrives as a run of blocks —
    /// narrate, call a tool, narrate, call a tool, answer — and the transport
    /// discards each block at the tool boundary so the reply is the last block
    /// alone. On screen that was one mutable line being written and overwritten
    /// twelve times, and in the log it was eleven sentences that never existed.
    ///
    /// Committing each block as it finishes fixes both at once: the transcript
    /// only ever GAINS lines, and the ones it gains are everything she said.
    ///
    /// Its own variant rather than `AgentResult` because display and memory are
    /// different questions. This renders (the display filter is a deny-list)
    /// but is deliberately absent from both `conversation_history` and the
    /// durable archive: a dozen thinking-aloud lines per turn would evict real
    /// conversation from the replay window she actually remembers, and answer
    /// the question "what did we say about this" with her own footnotes.
    Narration,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PlannerDecision {
    AdvisoryResponse {
        message: String,
    },
    LocalCommandSuggestion {
        message: String,
        suggested_command: String,
    },
    ClarificationNeeded {
        question: String,
    },
    BlockedByMissingPermission {
        message: String,
        missing_permission: String,
    },
    FutureAgentTaskPlaceholder {
        message: String,
        task: String,
    },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PlannerRequest {
    pub prompt: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PlannerResponse {
    pub provider: String,
    pub decision: PlannerDecision,
}

pub trait PlannerProvider: Send + Sync {
    fn plan(&self, request: PlannerRequest) -> Result<PlannerResponse, String>;
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum LocalCommandOutcome {
    Snapshot,
    PlannerRequired(PlannerRequest),
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct MissionControlSnapshot {
    pub snapshot_revision: u64,
    pub application_state: ApplicationStateSnapshot,
    pub runtime_status: String,
    pub kernel_status: String,
    pub event_system_status: String,
    pub event_count: usize,
    pub latest_event_summary: String,
    pub active_tasks: Vec<ActiveTask>,
    pub pending_approvals: Vec<PendingApproval>,
    pub session_reports: Vec<SessionReportSummary>,
    pub recent_activity: Vec<ActivityEntry>,
    pub conversation_log: Vec<ConversationEntry>,
    pub projects: Vec<eevee_actions::ProjectRecord>,
    pub agent_reports: Vec<eevee_actions::AgentReport>,
    pub supervision: SupervisionSnapshot,
    pub memory: MemorySummary,
    pub memory_records: Vec<MemoryRecordUiSummary>,
    pub memory_settings: OwnerMemorySettings,
    pub agent_identities: Vec<AgentIdentity>,
    pub activity_reports: Vec<ActivityReport>,
    pub goals: Vec<GoalExecutionUiSummary>,
    pub recommendations: Vec<RecommendationUiSummary>,
    pub recommendation_evaluation: RecommendationEvaluationUiSummary,
    pub recommendation_proactivity: eevee_actions::ProactivityLevel,
    pub analytics: AnalyticsUiSummary,
    pub scheduling: SchedulingUiSummary,
    pub agent_executions: Vec<AgentExecutionUiProjection>,
    pub tool_activity: Vec<ToolActivityUiProjection>,
    pub narration: Vec<NarrationUiProjection>,
    pub system_status: SystemStatusProjection,
    pub tools: Vec<ToolUiProjection>,
    pub authorizations: Vec<AuthorizationUiSummary>,
    pub all_work_paused: bool,
    pub emergency_shutdown_requested: bool,
    pub owner_settings: eevee_actions::OwnerNavigationSettings,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct AuthorizationUiSummary {
    pub authorization_id: String,
    pub goal_id: String,
    pub tool_ids: Vec<String>,
    pub project_id: Option<String>,
    pub revoked: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct GoalStepUiSummary {
    pub step_id: String,
    pub title: String,
    pub status: eevee_actions::StepStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub completed_at_unix_ms: Option<u64>,
    pub evidence_ids: Vec<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct GoalBlockerUiSummary {
    pub blocker_id: String,
    pub kind: String,
    pub summary: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub smallest_owner_action: Option<String>,
    pub created_at_unix_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resolved_at_unix_ms: Option<u64>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceVerificationStatus {
    Confirmed,
    Unverified,
    Rejected,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct GoalEvidenceUiSummary {
    pub evidence_id: String,
    pub kind: String,
    pub label: String,
    pub summary: String,
    pub verification_status: EvidenceVerificationStatus,
    pub basis: eevee_actions::EvidenceBasis,
    pub source: String,
    pub captured_at_unix_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub artifact_reference: Option<String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum GoalUiAction {
    Pause,
    Cancel,
    Reprioritize,
    Resume,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct GoalExecutionUiSummary {
    pub goal_id: String,
    pub owner_request: String,
    pub objective: String,
    pub status: eevee_actions::GoalStatus,
    pub attempts: u16,
    pub max_attempts: u16,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub current_step: Option<GoalStepUiSummary>,
    pub completed_steps: Vec<GoalStepUiSummary>,
    pub blockers: Vec<GoalBlockerUiSummary>,
    pub evidence: Vec<GoalEvidenceUiSummary>,
    pub allowed_actions: Vec<GoalUiAction>,
    pub priority: domains::TaskPriority,
    pub created_at_unix_ms: u64,
    pub updated_at_unix_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub completed_at_unix_ms: Option<u64>,
    pub revision: u64,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RecommendationDisposition {
    Accept,
    Reject,
    Dismiss,
    Ignore,
}

/// Where one of Eevee's own consent requests has got to.
///
/// Three states rather than the Kernel's six, because the socket handler that
/// reads this has exactly three moves: go ahead, tell him no and say why, or
/// keep waiting. Collapsing denied/revoked/expired/forgotten into one
/// `Refused` carrying its own sentence means a waiting loop cannot mistake any
/// of them for a yes, and she still has something true to say out loud.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ConsentOutcome {
    Pending,
    Granted,
    Refused(&'static str),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RecommendationApprovalUiStatus {
    NotRequired,
    Required,
    Pending,
    Approved,
    Denied,
    Expired,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RecommendationUiAction {
    Accept,
    Reject,
    Dismiss,
    Execute,
    ShowEvidence,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct RecommendationEvidenceUiSummary {
    pub evidence_id: String,
    pub source: String,
    pub summary: String,
    pub basis: eevee_actions::EvidenceBasis,
    pub observed_at_unix_ms: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct RecommendationUiSummary {
    pub recommendation_id: String,
    pub rank: usize,
    pub title: String,
    pub summary: String,
    pub rationale: String,
    pub confidence: eevee_actions::RecommendationConfidence,
    pub urgency: eevee_actions::RecommendationUrgency,
    pub category: eevee_actions::RecommendationCategory,
    pub expected_benefit: String,
    pub risk: String,
    pub status: eevee_actions::RecommendationStatus,
    pub approval_requirement: RecommendationApprovalUiStatus,
    pub evidence: Vec<RecommendationEvidenceUiSummary>,
    pub allowed_actions: Vec<RecommendationUiAction>,
    pub created_at_unix_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expires_at_unix_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub disabled_reason: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct RecommendationEvaluationUiSummary {
    pub status: RecommendationEvaluationOutcome,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub evaluated_at_unix_ms: Option<u64>,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub struct RuntimeSession {
    pub session_id: String,
    pub started_at_unix_ms: u64,
    pub ended_at_unix_ms: Option<u64>,
    pub duration_ms: Option<u64>,
    pub tasks_created: u64,
    pub tasks_completed: u64,
    pub approvals_requested: u64,
    pub approvals_resolved: u64,
    pub planner_requests: u64,
    pub runtime_events: u64,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct RuntimeSessionReport {
    pub previous_session: Option<RuntimeSession>,
    pub outstanding_tasks: usize,
    pub pending_approvals: usize,
    pub runtime_health: String,
}

#[derive(Clone, Debug)]
struct SessionManager {
    current_session: RuntimeSession,
    session_history: Vec<RuntimeSession>,
    current_report: RuntimeSessionReport,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
pub struct PersistedRuntimeState {
    #[serde(default)]
    pub snapshot_revision: u64,
    #[serde(default)]
    pub supervision: Supervisor,
    #[serde(default)]
    pub memory: MemoryService,
    #[serde(default)]
    pub application_state: Option<EeveeApplicationState>,
    #[serde(default)]
    pub owner_location: Option<String>,
    /// What he asked to be told later. `#[serde(default)]` so a database
    /// written before reminders existed still loads.
    #[serde(default)]
    pub reminders: reminders::Reminders,
    /// Work she handed off, and what came back.
    ///
    /// Persisted because the failure it prevents is the worst one this project
    /// has: a job that finishes while the app is restarting, whose result is
    /// simply lost. He would have asked for something, been told "on it", and
    /// never heard another word — indistinguishable from her having ignored
    /// him.
    #[serde(default)]
    pub deputies: deputy::Deputies,
    /// What she has started on her own, and when.
    ///
    /// Persisted for the same reason as the deputies above, and for one more:
    /// the rate limits in `initiative` are the only thing standing between
    /// "autonomous" and "spawns an agent every minute", and a counter that
    /// resets on relaunch bounds nothing on a machine that gets relaunched.
    #[serde(default)]
    pub initiative: initiative::InitiativeLog,
    /// Which build of Eevee wrote this record.
    ///
    /// The only way she can tell a reinstall from a crash: on the next start
    /// the running executable is compared against this. `None` on a database
    /// written before it existed, which reads as "no idea what ran last time" —
    /// and therefore not as an update, because announcing one on the strength of
    /// a missing field would make every first launch a false alarm.
    #[serde(default)]
    pub last_build: Option<relaunch::BuildIdentity>,
    #[serde(default)]
    pub current_project_id: Option<String>,
    #[serde(default)]
    pub core_registry: core_registry::CoreRegistryState,
    #[serde(default)]
    pub domain_state: eevee_domains::DomainState,
    #[serde(default)]
    pub goal_execution: GoalExecutionService,
    #[serde(default)]
    pub recommendations: RecommendationService,
    #[serde(default)]
    pub analytics: AnalyticsService,
    #[serde(default)]
    pub scheduling: SchedulingService,
    #[serde(default)]
    pub agent_execution: AgentExecutionCoordinator,
    pub conversation_log: Vec<ConversationEntry>,
    pub recent_activity: Vec<ActivityEntry>,
    pub task_history: Vec<ActiveTask>,
    pub approval_history: Vec<PendingApproval>,
    pub session_reports: Vec<SessionReportSummary>,
    pub sessions: Vec<RuntimeSession>,
    pub latest_event_summary: Option<String>,
    pub projects: Vec<eevee_actions::ProjectRecord>,
    pub agent_reports: Vec<eevee_actions::AgentReport>,
}

fn event_label(event: &eevee_actions::AgentEvent) -> &'static str {
    use eevee_actions::AgentEvent as AE;
    match event {
        AE::Heartbeat { .. } => "heartbeat",
        AE::Progress { .. } => "progress",
        AE::StateChanged { .. } => "state changed",
        AE::Transcript { .. } => "spoke",
        AE::ToolCallStarted { .. } => "tool call",
        AE::ToolCallFinished { .. } => "tool result",
        AE::ApprovalNeeded { .. } => "approval needed",
        AE::DelegationRequested { .. } => "delegation requested",
        AE::ReportRecorded { .. } => "report recorded",
        AE::Completed { .. } => "completed",
        AE::Failed { .. } => "failed",
    }
}

#[cfg(test)]
fn goal_ui_summary(
    goal: &eevee_actions::GoalExecutionState,
    snapshot_revision: u64,
) -> GoalExecutionUiSummary {
    goal_ui_summary_with_priority(goal, snapshot_revision, domains::TaskPriority::Normal)
}

fn goal_ui_summary_with_priority(
    goal: &eevee_actions::GoalExecutionState,
    snapshot_revision: u64,
    priority: domains::TaskPriority,
) -> GoalExecutionUiSummary {
    let steps = goal
        .plan
        .as_ref()
        .map_or(&[][..], |plan| plan.steps.as_slice());
    let step_summary = |step: &eevee_actions::GoalStep| GoalStepUiSummary {
        step_id: step.id.to_string(),
        title: step.objective.clone(),
        status: step.status,
        summary: step
            .current_attempt_id
            .as_ref()
            .and_then(|attempt_id| {
                goal.execution_attempts
                    .iter()
                    .find(|attempt| &attempt.id == attempt_id)
            })
            .and_then(|attempt| {
                attempt.receipt.as_ref().and_then(|receipt| {
                    receipt
                        .failure
                        .as_ref()
                        .map(|failure| failure.message.clone())
                })
            }),
        completed_at_unix_ms: step.completed_at_unix_ms,
        evidence_ids: goal
            .evidence
            .iter()
            .filter(|evidence| evidence.step_id.as_ref() == Some(&step.id))
            .map(|evidence| evidence.id.to_string())
            .collect(),
    };
    let current_step = steps
        .iter()
        .find(|step| step.status == eevee_actions::StepStatus::Failed)
        .or_else(|| {
            steps.iter().find(|step| {
                matches!(
                    step.status,
                    eevee_actions::StepStatus::Executing
                        | eevee_actions::StepStatus::Verifying
                        | eevee_actions::StepStatus::AwaitingApproval
                        | eevee_actions::StepStatus::Blocked
                        | eevee_actions::StepStatus::Interrupted
                        | eevee_actions::StepStatus::Ready
                )
            })
        })
        .map(step_summary);
    let completed_steps = steps
        .iter()
        .filter(|step| step.status == eevee_actions::StepStatus::Completed)
        .map(step_summary)
        .collect();
    let blockers = goal
        .blockers
        .iter()
        .map(|blocker| GoalBlockerUiSummary {
            blocker_id: blocker.id.to_string(),
            kind: blocker_category_label(&blocker.category).into(),
            summary: blocker.message.clone(),
            smallest_owner_action: Some(blocker.required_action.clone()),
            created_at_unix_ms: blocker.created_at_unix_ms,
            resolved_at_unix_ms: blocker.resolved_at_unix_ms,
        })
        .collect();
    let evidence = goal
        .evidence
        .iter()
        .map(|evidence| GoalEvidenceUiSummary {
            evidence_id: evidence.id.to_string(),
            kind: evidence_kind_label(&evidence.evidence_kind),
            label: evidence.verification_result.summary.clone(),
            summary: evidence.observed_tool_result_summary.clone(),
            verification_status: match evidence.verdict {
                eevee_actions::EvidenceVerdict::Verified => EvidenceVerificationStatus::Confirmed,
                eevee_actions::EvidenceVerdict::Rejected => EvidenceVerificationStatus::Rejected,
                eevee_actions::EvidenceVerdict::Unverified => {
                    EvidenceVerificationStatus::Unverified
                }
            },
            basis: evidence.basis,
            source: evidence_source_label(&evidence.source),
            captured_at_unix_ms: evidence.recorded_at_unix_ms,
            artifact_reference: evidence.references.first().map(evidence_reference_label),
        })
        .collect();
    let mut allowed_actions = Vec::new();
    if !goal.status.is_terminal() {
        allowed_actions.push(GoalUiAction::Cancel);
        allowed_actions.push(GoalUiAction::Reprioritize);
        if goal.paused_from_status.is_none() {
            allowed_actions.push(GoalUiAction::Pause);
        }
    }
    if goal.paused_from_status.is_some() || goal_can_request_resume(goal) {
        allowed_actions.push(GoalUiAction::Resume);
    }

    GoalExecutionUiSummary {
        goal_id: goal.id.to_string(),
        owner_request: goal.owner_request.clone(),
        objective: goal.objective.clone(),
        status: goal.status,
        attempts: goal.attempts,
        max_attempts: goal.max_attempts,
        current_step,
        completed_steps,
        blockers,
        evidence,
        allowed_actions,
        priority,
        created_at_unix_ms: goal.created_at_unix_ms,
        updated_at_unix_ms: goal.updated_at_unix_ms,
        completed_at_unix_ms: goal.completed_at_unix_ms,
        revision: snapshot_revision,
    }
}

fn recommendation_ui_summary(
    recommendation: &eevee_actions::Recommendation,
    rank: usize,
    goal_execution: &GoalExecutionService,
    approval_history: &[PendingApproval],
    registry: &ToolRegistry,
) -> RecommendationUiSummary {
    let mut allowed_actions = match recommendation.status {
        eevee_actions::RecommendationStatus::Active => vec![
            RecommendationUiAction::Accept,
            RecommendationUiAction::Reject,
            RecommendationUiAction::Dismiss,
        ],
        eevee_actions::RecommendationStatus::Accepted
            if recommendation.proposed_action.is_some() =>
        {
            vec![
                RecommendationUiAction::Execute,
                RecommendationUiAction::Dismiss,
            ]
        }
        eevee_actions::RecommendationStatus::Accepted => {
            vec![RecommendationUiAction::Dismiss]
        }
        eevee_actions::RecommendationStatus::ActionBlocked => {
            vec![RecommendationUiAction::Dismiss]
        }
        eevee_actions::RecommendationStatus::Candidate
        | eevee_actions::RecommendationStatus::Rejected
        | eevee_actions::RecommendationStatus::Dismissed
        | eevee_actions::RecommendationStatus::Executing
        | eevee_actions::RecommendationStatus::Completed
        | eevee_actions::RecommendationStatus::Ignored
        | eevee_actions::RecommendationStatus::Expired
        | eevee_actions::RecommendationStatus::Superseded => Vec::new(),
    };
    if !recommendation.evidence.is_empty() {
        allowed_actions.push(RecommendationUiAction::ShowEvidence);
    }

    let disabled_reason = recommendation.proposed_action.as_ref().and_then(|action| {
        registry
            .require_available(&action.tool_id)
            .err()
            .map(|_| "The registered execution tool is currently unavailable.".to_string())
    });
    if disabled_reason.is_some() {
        allowed_actions.retain(|action| *action != RecommendationUiAction::Execute);
    }

    RecommendationUiSummary {
        recommendation_id: recommendation.id.to_string(),
        rank,
        title: recommendation.title.clone(),
        summary: recommendation.summary.clone(),
        rationale: recommendation.rationale.clone(),
        confidence: recommendation.confidence,
        urgency: recommendation.urgency,
        category: recommendation.category,
        expected_benefit: recommendation.expected_benefit.clone().unwrap_or_default(),
        risk: recommendation.risk.clone().unwrap_or_default(),
        status: recommendation.status,
        approval_requirement: recommendation_approval_ui_status(
            recommendation,
            goal_execution,
            approval_history,
        ),
        evidence: recommendation
            .evidence
            .iter()
            .map(|evidence| RecommendationEvidenceUiSummary {
                evidence_id: evidence.id.to_string(),
                source: evidence_source_label(&evidence.source),
                summary: evidence.summary.clone(),
                basis: evidence.basis,
                observed_at_unix_ms: evidence.observed_at_unix_ms,
            })
            .collect(),
        allowed_actions,
        created_at_unix_ms: recommendation.created_at_unix_ms,
        expires_at_unix_ms: recommendation.expires_at_unix_ms,
        disabled_reason,
    }
}

fn recommendation_approval_ui_status(
    recommendation: &eevee_actions::Recommendation,
    goal_execution: &GoalExecutionService,
    approval_history: &[PendingApproval],
) -> RecommendationApprovalUiStatus {
    if !recommendation.requires_approval {
        return RecommendationApprovalUiStatus::NotRequired;
    }
    let Some(goal_id) = recommendation.execution_goal_id.as_deref() else {
        return RecommendationApprovalUiStatus::Required;
    };

    if let Some(status) = approval_history
        .iter()
        .rev()
        .find(|approval| {
            approval
                .binding
                .as_ref()
                .is_some_and(|binding| binding.goal_id == goal_id)
        })
        .map(|approval| &approval.status)
    {
        return match status {
            ApprovalStatus::Pending => RecommendationApprovalUiStatus::Pending,
            ApprovalStatus::Approved | ApprovalStatus::Consumed => {
                RecommendationApprovalUiStatus::Approved
            }
            ApprovalStatus::Denied | ApprovalStatus::Revoked => {
                RecommendationApprovalUiStatus::Denied
            }
            ApprovalStatus::Expired => RecommendationApprovalUiStatus::Expired,
        };
    }

    eevee_actions::GoalId::new(goal_id.to_string())
        .ok()
        .and_then(|goal_id| goal_execution.goal(&goal_id).ok())
        .map_or(
            RecommendationApprovalUiStatus::Required,
            |goal| match goal.status {
                eevee_actions::GoalStatus::AwaitingApproval => {
                    RecommendationApprovalUiStatus::Pending
                }
                eevee_actions::GoalStatus::Executing
                | eevee_actions::GoalStatus::Verifying
                | eevee_actions::GoalStatus::Completed => RecommendationApprovalUiStatus::Approved,
                eevee_actions::GoalStatus::Blocked
                | eevee_actions::GoalStatus::Failed
                | eevee_actions::GoalStatus::Cancelled => RecommendationApprovalUiStatus::Denied,
                eevee_actions::GoalStatus::Queued | eevee_actions::GoalStatus::Planning => {
                    RecommendationApprovalUiStatus::Required
                }
            },
        )
}

fn goal_can_request_resume(goal: &eevee_actions::GoalExecutionState) -> bool {
    if goal.status != eevee_actions::GoalStatus::Blocked || goal.attempts >= goal.max_attempts {
        return false;
    }
    let Some(plan) = &goal.plan else {
        return goal.blockers.iter().any(|blocker| {
            blocker.active
                && blocker.step_id.is_none()
                && blocker.code == "planning_interrupted_by_restart"
        });
    };
    let Some(step) = plan
        .steps
        .iter()
        .find(|step| step.status == eevee_actions::StepStatus::Failed)
    else {
        return false;
    };
    if step.pending_retry.is_some()
        || step.attempt_ids.len() >= usize::from(step.max_attempts)
        || plan.steps.iter().any(|candidate| {
            candidate.id != step.id
                && matches!(
                    candidate.status,
                    eevee_actions::StepStatus::Executing
                        | eevee_actions::StepStatus::Verifying
                        | eevee_actions::StepStatus::Blocked
                        | eevee_actions::StepStatus::AwaitingApproval
                        | eevee_actions::StepStatus::Interrupted
                        | eevee_actions::StepStatus::Failed
                )
        })
    {
        return false;
    }
    let Some(attempt_id) = &step.current_attempt_id else {
        return false;
    };
    let Some(attempt) = goal
        .execution_attempts
        .iter()
        .find(|attempt| attempt.id == *attempt_id && attempt.step_id == step.id)
    else {
        return false;
    };
    let Some(failed) = goal
        .failed_approaches
        .iter()
        .rev()
        .find(|failed| failed.attempt_id == attempt.id)
    else {
        return false;
    };
    let retry_codes = &attempt
        .invocation
        .action
        .retry_policy
        .retryable_failure_codes;
    if !failed.failure.retryable
        || (!retry_codes.is_empty() && !retry_codes.iter().any(|code| code == &failed.failure.code))
    {
        return false;
    }
    let active_blockers = goal
        .blockers
        .iter()
        .filter(|blocker| blocker.active)
        .collect::<Vec<_>>();
    !active_blockers.is_empty()
        && active_blockers.iter().all(|blocker| {
            blocker.step_id.as_ref() == Some(&step.id)
                && blocker.code == "retry_material_change_required"
                && blocker.id.as_str() == attempt.id.as_str()
        })
}

fn blocker_category_label(category: &eevee_actions::BlockerCategory) -> &'static str {
    use eevee_actions::BlockerCategory as Category;
    match category {
        Category::Approval => "approval",
        Category::Permission => "permission",
        Category::Dependency => "dependency",
        Category::Safety => "safety",
        Category::Legal => "legal",
        Category::Financial => "financial",
        Category::Technical => "technical",
        Category::Verification => "verification",
        Category::Cancelled => "cancelled",
        Category::HumanControl => "human_control",
    }
}

fn evidence_kind_label(kind: &eevee_actions::EvidenceKind) -> String {
    use eevee_actions::EvidenceKind as Kind;
    match kind {
        Kind::ToolReceipt => "tool_receipt".into(),
        Kind::RuntimeState => "runtime_state".into(),
        Kind::ProcessExit => "process_exit".into(),
        Kind::FileDigest => "file_digest".into(),
        Kind::ApiRoundTrip => "api_round_trip".into(),
        Kind::ProviderReceipt => "provider_receipt".into(),
        Kind::VisibleState => "visible_state".into(),
        Kind::TestResult => "test_result".into(),
        Kind::Custom(label) => label.clone(),
    }
}

fn evidence_source_label(source: &eevee_actions::EvidenceSource) -> String {
    use eevee_actions::EvidenceSource as Source;
    match source {
        Source::Tool {
            tool_id,
            tool_version,
            invocation_id,
        } => format!("{tool_id}@{tool_version}:{invocation_id}"),
        Source::Runtime {
            component,
            snapshot_id,
        } => format!("{component}:{snapshot_id}"),
        Source::Test { suite, run_id } => format!("{suite}:{run_id}"),
        Source::Agent { agent_id, run_id } => format!("{agent_id}:{run_id}"),
        Source::OwnerApproval { approval_id } => format!("owner:{approval_id}"),
    }
}

fn evidence_reference_label(reference: &eevee_actions::EvidenceReference) -> String {
    use eevee_actions::EvidenceReference as Reference;
    match reference {
        Reference::Artifact { locator, digest } => digest
            .as_ref()
            .map_or_else(|| locator.clone(), |digest| format!("{locator}#{digest}")),
        Reference::Process {
            process_id,
            executable,
        } => format!("{executable}:{process_id}"),
        Reference::Log { source, locator } => format!("{source}:{locator}"),
        Reference::Api {
            provider,
            reference_id,
        } => format!("{provider}:{reference_id}"),
        Reference::Application {
            application_id,
            state_reference,
        } => format!("{application_id}:{state_reference}"),
    }
}

#[derive(Clone, Copy)]
struct RuntimeTaskProjection {
    title: &'static str,
    running_step: &'static str,
    agent_name: &'static str,
    work_description: &'static str,
}

impl RuntimeTaskProjection {
    fn terminal_step(self, status: eevee_actions::AgentTaskStatus) -> String {
        use eevee_actions::AgentTaskStatus;

        match status {
            AgentTaskStatus::Completed => {
                format!("{} completed {}", self.agent_name, self.work_description)
            }
            AgentTaskStatus::Blocked => {
                format!(
                    "{} is blocked on {}",
                    self.agent_name, self.work_description
                )
            }
            AgentTaskStatus::Failed => {
                format!(
                    "{} failed during {}",
                    self.agent_name, self.work_description
                )
            }
            AgentTaskStatus::Cancelled => {
                format!(
                    "{}'s {} was cancelled",
                    self.agent_name, self.work_description
                )
            }
            AgentTaskStatus::TimedOut => {
                format!("{}'s {} timed out", self.agent_name, self.work_description)
            }
        }
    }
}

fn runtime_task_projection(agent_id: &str) -> Option<RuntimeTaskProjection> {
    match agent_id {
        "eevee-clip-scout" => Some(RuntimeTaskProjection {
            title: "Scout — clip sourcing",
            running_step: "Scout is sourcing and validating recent clips",
            agent_name: "Scout",
            work_description: "clip sourcing and validation",
        }),
        "eevee-video-editor" => Some(RuntimeTaskProjection {
            title: "Remy — video editing and staging",
            running_step: "Remy is editing and staging the private draft",
            agent_name: "Remy",
            work_description: "video editing and staging",
        }),
        "eevee-channel-analyst" => Some(RuntimeTaskProjection {
            title: "Ada — channel analytics",
            running_step: "Ada is refreshing channel analytics",
            agent_name: "Ada",
            work_description: "channel analytics",
        }),
        "eevee-connectivity" => Some(RuntimeTaskProjection {
            title: "Eevee — Hermes connectivity",
            running_step: "Eevee is verifying Hermes connectivity",
            agent_name: "Eevee",
            work_description: "Hermes connectivity verification",
        }),
        _ => None,
    }
}

fn sanitized_runtime_projection_task_id(task_id: &str) -> Option<String> {
    let task_id = task_id.trim();
    if task_id.is_empty()
        || task_id.len() > 160
        || !task_id.bytes().all(|value| {
            value.is_ascii_alphanumeric() || matches!(value, b'-' | b'_' | b'.' | b':')
        })
    {
        return None;
    }
    Some(task_id.to_string())
}

/// Callback invoked for every event the runtime records. Used to tee
/// Domain/Audit events into the durable audit log without giving the
/// runtime any I/O of its own.
pub type EventSink = Box<dyn Fn(&EventEnvelope) + Send>;

/// Debug-safe holder so `EeveeRuntime` can keep deriving `Debug`.
#[derive(Default)]
pub struct EventSinkHolder(Option<EventSink>);

impl EventSinkHolder {
    fn get(&self) -> Option<&EventSink> {
        self.0.as_ref()
    }
}

impl std::fmt::Debug for EventSinkHolder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(if self.0.is_some() {
            "EventSink(set)"
        } else {
            "EventSink(unset)"
        })
    }
}

#[derive(Debug)]
pub struct EeveeRuntime {
    snapshot_revision: u64,
    application_state: EeveeStateMachine,
    status: RuntimeStatus,
    event_system_status: EventSystemStatus,
    kernel: Kernel,
    event_log: Vec<EventEnvelope>,
    active_tasks: Vec<ActiveTask>,
    session_reports: Vec<SessionReportSummary>,
    recent_activity: Vec<ActivityEntry>,
    conversation_log: Vec<ConversationEntry>,
    /// Everything actually said, within retention. `conversation_log` bounds
    /// what is replayed; this bounds what is kept.
    conversation_archive: ConversationArchive,
    owner_location: Option<String>,
    reminders: reminders::Reminders,
    deputies: deputy::Deputies,
    initiative: initiative::InitiativeLog,
    /// Which build of herself is running. See [`relaunch::BuildIdentity`].
    current_build: Option<relaunch::BuildIdentity>,
    /// What the last start-up found, including whether it followed an install.
    restart_facts: relaunch::RestartFacts,
    /// What the owner is currently talking about; see `TopicRef`.
    active_topic: Option<TopicRef>,
    current_project_id: Option<String>,
    projects: Vec<eevee_actions::ProjectRecord>,
    core_registry: core_registry::CoreRegistryState,
    domain_state: eevee_domains::DomainState,
    agent_reports: Vec<eevee_actions::AgentReport>,
    /// The original agent-supervision subsystem: heartbeats, incidents,
    /// escalation, a morning summary.
    ///
    /// # It is populated only by tests
    ///
    /// Every writer — `register_supervised_job`, `configure_supervised_agents`,
    /// `mark_supervised_job_retrying`, `supervise_failure`,
    /// `supervise_recovery`, `escalate_supervision_incident` — has callers in
    /// this crate's own `#[cfg(test)]` module and nowhere else, and every
    /// reader (`monitor_heartbeats`, `get_morning_summary`,
    /// `get_incident_history`, `get_recent_failures`, `get_agent_summary`,
    /// `get_active_jobs`) has no caller at all.
    ///
    /// What actually supervises background work today is `deputies` — see
    /// `deputy::Deputies::next_checkin` and `run_deputy_tick` in the desktop
    /// crate — together with the agent-execution ledger. Those are live and
    /// tested against real runs.
    ///
    /// Written down rather than removed because ripping out a complete,
    /// well-tested subsystem is the owner's call, not a cleanup. Written down
    /// AT ALL because `monitor_heartbeats` reads exactly like a heartbeat
    /// monitor that runs. No heartbeat is monitored; a worker that hangs is
    /// caught by the deputy check-in, not by this.
    supervision: Supervisor,
    memory: MemoryService,
    goal_execution: GoalExecutionService,
    recommendations: RecommendationService,
    analytics: AnalyticsService,
    scheduling: SchedulingService,
    agent_execution: AgentExecutionCoordinator,
    tool_registry: ToolRegistry,
    reported_subsystem_health: ReportedSubsystemHealth,
    next_task_id: u64,
    next_activity_id: u64,
    next_conversation_id: u64,
    latest_event_summary: String,
    session_manager: SessionManager,
    event_sink: EventSinkHolder,
}

impl Default for EeveeRuntime {
    fn default() -> Self {
        let mut session_manager = SessionManager::new(Vec::new());
        session_manager.update_report(0, 0, "starting");
        Self {
            snapshot_revision: 0,
            application_state: EeveeStateMachine::default(),
            status: RuntimeStatus::Starting,
            event_system_status: EventSystemStatus::Ready,
            kernel: Kernel::default(),
            event_log: Vec::new(),
            event_sink: EventSinkHolder::default(),
            active_tasks: Vec::new(),
            session_reports: default_session_reports(),
            recent_activity: Vec::new(),
            conversation_log: default_conversation_log(),
            conversation_archive: ConversationArchive::default(),
            owner_location: None,
            reminders: reminders::Reminders::new(),
            deputies: deputy::Deputies::new(),
            initiative: initiative::InitiativeLog::default(),
            current_build: None,
            restart_facts: relaunch::RestartFacts::default(),
            active_topic: None,
            current_project_id: None,
            projects: Vec::new(),
            core_registry: core_registry::CoreRegistryState::default(),
            domain_state: eevee_domains::DomainState::default(),
            agent_reports: Vec::new(),
            supervision: Supervisor::default(),
            memory: MemoryService::default(),
            goal_execution: GoalExecutionService::default(),
            recommendations: RecommendationService::default(),
            analytics: AnalyticsService::default(),
            scheduling: SchedulingService::default(),
            agent_execution: AgentExecutionCoordinator::default(),
            tool_registry: ToolRegistry::eevee_defaults(),
            reported_subsystem_health: ReportedSubsystemHealth::default(),
            next_task_id: 1,
            next_activity_id: 1,
            next_conversation_id: 1,
            latest_event_summary: "Runtime initialized without user events".to_string(),
            session_manager,
        }
    }
}

impl SessionManager {
    fn new(mut session_history: Vec<RuntimeSession>) -> Self {
        let now = now_unix_ms();
        let previous_session = session_history.last_mut().map(|session| {
            if session.ended_at_unix_ms.is_none() {
                session.finish(now);
            }
            session.clone()
        });
        let current_session = RuntimeSession::new(now);
        let report = RuntimeSessionReport::new(previous_session.as_ref(), 0, 0, "starting");

        Self {
            current_session,
            session_history,
            current_report: report,
        }
    }

    fn update_report(
        &mut self,
        outstanding_tasks: usize,
        pending_approvals: usize,
        runtime_health: &str,
    ) {
        let previous_session = self.session_history.last();
        self.current_report = RuntimeSessionReport::new(
            previous_session,
            outstanding_tasks,
            pending_approvals,
            runtime_health,
        );
    }

    fn persistable_sessions(&self) -> Vec<RuntimeSession> {
        let mut sessions = self.session_history.clone();
        sessions.push(self.current_session.clone());
        sessions
    }

    fn finalize_current_session(&mut self, runtime_events: u64) {
        self.current_session.runtime_events = runtime_events;
        self.current_session.finish(now_unix_ms());
    }

    fn reset_for_local_history_clear(&mut self) {
        *self = Self::new(Vec::new());
    }

    fn count_task_created(&mut self) {
        self.current_session.tasks_created += 1;
    }

    fn count_task_completed(&mut self) {
        self.current_session.tasks_completed += 1;
    }

    fn count_approval_requested(&mut self) {
        self.current_session.approvals_requested += 1;
    }

    fn count_approval_resolved(&mut self) {
        self.current_session.approvals_resolved += 1;
    }

    fn count_planner_request(&mut self) {
        self.current_session.planner_requests += 1;
    }

    fn count_runtime_event(&mut self) {
        self.current_session.runtime_events += 1;
    }
}

impl RuntimeSession {
    fn new(started_at_unix_ms: u64) -> Self {
        Self {
            session_id: format!("session-{}", started_at_unix_ms),
            started_at_unix_ms,
            ended_at_unix_ms: None,
            duration_ms: None,
            tasks_created: 0,
            tasks_completed: 0,
            approvals_requested: 0,
            approvals_resolved: 0,
            planner_requests: 0,
            runtime_events: 0,
        }
    }

    fn finish(&mut self, ended_at_unix_ms: u64) {
        self.ended_at_unix_ms = Some(ended_at_unix_ms);
        self.duration_ms = Some(ended_at_unix_ms.saturating_sub(self.started_at_unix_ms));
    }
}

impl RuntimeSessionReport {
    fn new(
        previous_session: Option<&RuntimeSession>,
        outstanding_tasks: usize,
        pending_approvals: usize,
        runtime_health: &str,
    ) -> Self {
        Self {
            previous_session: previous_session.cloned(),
            outstanding_tasks,
            pending_approvals,
            runtime_health: runtime_health.to_string(),
        }
    }
}

impl EeveeRuntime {
    pub fn configure_agent_identities(
        &mut self,
        identities: impl IntoIterator<Item = AgentIdentity>,
    ) {
        self.memory.configure_identities(identities);
    }

    /// Clear only the retired background-worker projections while preserving
    /// durable goal execution and the Kernel's append-only approval history.
    pub fn remove_all_background_worker_state(&mut self) {
        self.memory
            .configure_identities(std::iter::empty::<AgentIdentity>());
        self.supervision = Supervisor::default();
        self.active_tasks.clear();
        self.agent_reports.clear();
        self.latest_event_summary = "Eevee is ready".into();
        if matches!(
            self.application_state.snapshot().state,
            EeveeApplicationState::Warning | EeveeApplicationState::Error
        ) {
            let _ = self.transition_application_state(
                EeveeStateEvent::Recovered,
                "retired background state was cleared during startup",
            );
        }
    }

    pub fn remember_preference(
        &mut self,
        subject: String,
        project: Option<String>,
        content: String,
        source: String,
    ) -> Result<MemoryEntry, String> {
        self.memory
            .remember_preference(subject, project, content, source, now_unix_ms())
    }

    pub fn remember(&mut self, input: RememberInput) -> Result<MemoryEntry, String> {
        self.memory.remember(input, now_unix_ms())
    }

    /// Stores one memory with an explicit provenance, sensitivity, and scope.
    ///
    /// [`Self::remember`] derives those from a legacy source label and always
    /// produces `MemoryProviderExposure::Never`, so it cannot express a memory
    /// the owner wants a provider to see. This is the path that can, and it is
    /// still bounded by the owner's memory settings and the same validation.
    pub fn store_owner_memory(&mut self, input: StoreMemoryInput) -> Result<MemoryEntry, String> {
        self.memory.store_memory(input, now_unix_ms())
    }

    pub fn record_experience(&mut self, input: ExperienceInput) -> Result<MemoryEntry, String> {
        self.memory.record_experience(input, now_unix_ms())
    }

    pub fn record_correction(
        &mut self,
        subject: String,
        project: Option<String>,
        correction: String,
        supersedes: Option<String>,
    ) -> Result<MemoryEntry, String> {
        self.memory
            .record_correction(subject, project, correction, supersedes, now_unix_ms())
    }

    pub fn find_relevant_memories(&self, mut query: MemoryQuery) -> Vec<MemoryEntry> {
        query.now_unix_ms.get_or_insert_with(now_unix_ms);
        self.memory.find_relevant(&query)
    }

    pub fn get_verified_procedures(&self, mut query: MemoryQuery) -> Vec<MemoryEntry> {
        query.now_unix_ms.get_or_insert_with(now_unix_ms);
        self.memory.verified_procedures(&query)
    }

    pub fn mark_memory_superseded(
        &mut self,
        old_id: &str,
        replacement_id: &str,
    ) -> Result<(), String> {
        self.memory
            .mark_superseded(old_id, replacement_id, now_unix_ms())
    }

    pub fn get_agent_identity(&self, agent_id: &str) -> Option<AgentIdentity> {
        self.memory.identity(agent_id)
    }

    pub fn get_agent_activity_report(&self, job_id: &str) -> Option<ActivityReport> {
        self.supervision
            .job(job_id)
            .map(|job| self.memory.report_for_job(job))
    }

    pub fn get_incident_report(&self, incident_id: &str) -> Option<ActivityReport> {
        self.supervision
            .incident_history()
            .into_iter()
            .find(|incident| incident.incident_id == incident_id)
            .map(|incident| {
                let job = self.supervision.job(&incident.job_id);
                self.memory.report_for_incident(&incident, job)
            })
    }

    pub fn get_unreported_activity(&self) -> Vec<ActivityReport> {
        self.memory
            .unreported_activity(&self.supervision.snapshot())
    }

    pub fn get_unreported_events(&self) -> Vec<ActivityReport> {
        self.get_unreported_activity()
    }

    pub fn mark_activity_reported(&mut self, event_id: &str) {
        self.memory.mark_reported(event_id, now_unix_ms());
    }

    pub fn mark_event_reported(&mut self, event_id: &str) {
        self.mark_activity_reported(event_id);
    }

    pub fn memory_lessons_for_agent(
        &self,
        agent_id: &str,
        objective: &str,
        limit: usize,
    ) -> Vec<String> {
        self.memory
            .lessons_for_agent(agent_id, objective, limit, now_unix_ms())
    }

    pub fn configure_supervised_agents<I>(&mut self, agents: I)
    where
        I: IntoIterator<Item = (String, String)>,
    {
        self.supervision.configure_agents(agents);
    }

    pub fn register_supervised_job(
        &mut self,
        job_id: &str,
        agent_id: &str,
        agent_name: &str,
        objective: &str,
        correlation_id: &str,
    ) -> Result<(), String> {
        let result = self.supervision.register_job(
            job_id,
            agent_id,
            agent_name,
            objective,
            correlation_id,
            now_unix_ms(),
        );
        if result.is_ok() {
            eprintln!(
                "[supervision] transition job_id={job_id} agent_id={agent_id} from=none to=queued"
            );
            let _ = self.transition_application_state(
                EeveeStateEvent::DispatchStarted,
                format!("supervising job {job_id} for {agent_id}"),
            );
        }
        result
    }

    pub fn get_agent_summary(&self) -> AgentSummary {
        self.supervision.snapshot().summary
    }
    pub fn get_active_jobs(&self) -> Vec<SupervisedJob> {
        self.supervision.active_jobs()
    }
    pub fn get_recent_failures(&self) -> Vec<Incident> {
        self.supervision.recent_failures(25)
    }
    pub fn get_incident_history(&self) -> Vec<Incident> {
        self.supervision.incident_history()
    }
    pub fn get_morning_summary(&self) -> MorningSummary {
        self.supervision.morning_summary(now_unix_ms())
    }

    pub fn supervise_recovery(
        &mut self,
        job_id: &str,
        action: RecoveryAction,
        detail: &str,
        succeeded: bool,
        replacement_job_id: Option<String>,
    ) -> Result<(), String> {
        let job = self.supervision.job(job_id).cloned();
        self.supervision.recover(
            job_id,
            action,
            detail,
            succeeded,
            replacement_job_id,
            now_unix_ms(),
        )?;
        if let Some(job) = job {
            let _ = self.memory.record_experience(
                ExperienceInput {
                    category: MemoryCategory::Operational,
                    subject: format!("{} recovery", job.agent_id),
                    project: Some("Eevee".into()),
                    source: "supervision_recovery".into(),
                    goal: job.objective,
                    agent_id: Some(job.agent_id),
                    application: Some("Eevee".into()),
                    tool: Some("Hermes".into()),
                    observed_state: job
                        .failure
                        .unwrap_or_else(|| "supervised job required recovery".into()),
                    attempted_action: format!("{action:?}"),
                    expected_result: "return the worker to a verifiable completion path".into(),
                    actual_result: detail.into(),
                    failure_category: (!succeeded).then(|| "recovery_failed".into()),
                    user_correction: None,
                    successful_replacement_action: succeeded.then(|| detail.into()),
                    verification_evidence: Vec::new(),
                    app_or_tool_version: None,
                    verified: false,
                    succeeded,
                    related_job_id: Some(job_id.into()),
                    related_incident_id: None,
                },
                now_unix_ms(),
            );
        }
        Ok(())
    }

    pub fn supervise_failure(
        &mut self,
        job_id: &str,
        failure_type: &str,
        detail: &str,
        severity: IncidentSeverity,
    ) -> Result<String, String> {
        let job = self.supervision.job(job_id).cloned();
        let incident =
            self.supervision
                .fail(job_id, failure_type, detail, severity, now_unix_ms())?;
        if let Some(job) = job {
            let _ = self.memory.record_experience(
                ExperienceInput {
                    category: MemoryCategory::Operational,
                    subject: format!("{} failure", job.agent_id),
                    project: Some("Eevee".into()),
                    source: "supervision_incident".into(),
                    goal: job.objective,
                    agent_id: Some(job.agent_id),
                    application: Some("Eevee".into()),
                    tool: Some("Hermes".into()),
                    observed_state: detail.into(),
                    attempted_action: "run supervised job".into(),
                    expected_result: "verified completion".into(),
                    actual_result: detail.into(),
                    failure_category: Some(failure_type.into()),
                    user_correction: None,
                    successful_replacement_action: None,
                    verification_evidence: Vec::new(),
                    app_or_tool_version: None,
                    verified: false,
                    succeeded: false,
                    related_job_id: Some(job_id.into()),
                    related_incident_id: Some(incident.clone()),
                },
                now_unix_ms(),
            );
        }
        if let Some(task) = self.active_tasks.iter_mut().find(|task| task.id == job_id) {
            task.status = TaskStatus::Blocked;
            task.current_step = detail.to_string();
        }
        let _ = self.transition_application_state(
            EeveeStateEvent::FailureRaised,
            format!("supervision incident {incident}"),
        );
        Ok(incident)
    }

    pub fn monitor_heartbeats(
        &mut self,
        stale_ms: u64,
        frozen_ms: u64,
        dead_ms: u64,
    ) -> Vec<String> {
        let incidents =
            self.supervision
                .detect_expired(now_unix_ms(), stale_ms, frozen_ms, dead_ms);
        if !incidents.is_empty() {
            let has_dead = self.supervision.snapshot().jobs.iter().any(|job| {
                job.status == JobStatus::Failed && job.failure.as_deref() == Some("dead worker")
            });
            let event = if has_dead {
                EeveeStateEvent::FailureRaised
            } else {
                EeveeStateEvent::WarningRaised
            };
            let _ = self.transition_application_state(
                event,
                "agent heartbeat monitor detected an unhealthy worker",
            );
        }
        incidents
    }

    fn project_supervision_recovery(&mut self, reason: &str) {
        if self.supervision.has_open_incidents()
            || !matches!(
                self.application_state.snapshot().state,
                EeveeApplicationState::Warning | EeveeApplicationState::Error
            )
        {
            return;
        }
        let _ = self.transition_application_state(EeveeStateEvent::Recovered, reason);
        if !self.supervision.active_jobs().is_empty() {
            let _ = self.transition_application_state(
                EeveeStateEvent::DispatchStarted,
                "resuming supervised work",
            );
            let _ = self.transition_application_state(
                EeveeStateEvent::WorkerStarted,
                "supervised worker is healthy",
            );
        }
    }

    pub fn supervised_job(&self, job_id: &str) -> Option<SupervisedJob> {
        self.supervision.job(job_id).cloned()
    }
    pub fn mark_supervised_job_retrying(&mut self, job_id: &str) -> Result<(), String> {
        self.supervision.mark_retrying(job_id, now_unix_ms())
    }
    pub fn escalate_supervision_incident(&mut self, incident_id: &str) -> Result<(), String> {
        self.supervision
            .escalate_incident(incident_id, now_unix_ms())
    }

    /// Assemble one bounded, provider-neutral packet from authoritative state.
    /// It contains structured facts only; wording remains the model's job.
    pub fn conversation_context_for(&self, prompt: &str) -> ConversationContext {
        let intent = (!prompt.trim().is_empty()).then(|| ConversationIntent::classify(prompt));
        let normalized_prompt = prompt.trim().to_ascii_lowercase();
        let operational_context_requested = matches!(
            intent,
            Some(ConversationIntent::StatusRequest | ConversationIntent::TaskAssignment)
        ) || contains_any_normalized(
            &normalized_prompt,
            &[
                "active task",
                "current task",
                "pending approval",
                "current incident",
                "recent failure",
                "what broke",
                "what is running",
                "what's running",
                "what is waiting",
                "what's waiting",
                "progress update",
                "status update",
                "accomplished today",
                "accomplishments today",
            ],
        );
        let local_now = chrono::Local::now();
        let captured_at = ConversationTime {
            unix_ms: local_now.timestamp_millis().max(0) as u64,
            local_rfc3339: local_now.to_rfc3339(),
            utc_offset: local_now.offset().to_string(),
        };
        let mut active_tasks: Vec<ConversationTask> = Vec::new();
        for task in self
            .active_tasks
            .iter()
            .filter(|task| !matches!(task.status, TaskStatus::Completed))
        {
            if active_tasks.iter().any(|item| item.id == task.id) {
                continue;
            }
            active_tasks.push(ConversationTask {
                id: task.id.clone(),
                title: bounded_context_text(&task.title, 400),
                status: enum_label(&task.status),
                current_step: bounded_context_text(&task.current_step, 500),
                owner_agent_id: None,
                owner_agent_name: None,
                queued_at_unix_ms: None,
                started_at_unix_ms: None,
                last_heartbeat_unix_ms: None,
                last_progress_unix_ms: None,
                progress_percent: None,
                retries: 0,
                failures: 0,
                failure: None,
                verification_status: None,
                verification_evidence: Vec::new(),
            });
        }
        active_tasks.sort_by_key(|task| {
            std::cmp::Reverse(
                task.last_progress_unix_ms
                    .or(task.started_at_unix_ms)
                    .or(task.queued_at_unix_ms)
                    .unwrap_or_default(),
            )
        });
        active_tasks.truncate(12);

        let selected_project_id = self.current_project_id.as_deref().or_else(|| {
            self.core_registry
                .workspaces
                .active_project_id()
                .map(|id| id.as_str())
        });
        let selected_project = selected_project_id
            .and_then(|id| self.projects.iter().find(|project| project.id == id));
        let explicit_project_reference = selected_project.is_some_and(|project| {
            prompt_explicitly_mentions_project(&normalized_prompt, &project.id, &project.name)
        });
        let include_project_context = operational_context_requested || explicit_project_reference;
        let mut scoped_memory = self.memory.clone();
        let memories = scoped_memory
            .recall_scoped(&ScopedMemoryQuery {
                query: prompt.into(),
                // `User` is here because capture writes there: a fact or a
                // standing rule the owner stated is category `User`, and
                // without this the one thing he explicitly asked to be
                // remembered was the one thing no automatic query could reach.
                categories: vec![
                    MemoryCategory::User,
                    MemoryCategory::Operational,
                    MemoryCategory::Analytical,
                    MemoryCategory::Interaction,
                ],
                limit: Some(8),
                now_unix_ms: Some(captured_at.unix_ms),
                requester: MemoryRequester::Runtime,
                include_unconfirmed: false,
                allow_sensitive: false,
                allow_external: false,
                ..ScopedMemoryQuery::default()
            })
            .into_iter()
            .filter(|entry| {
                matches!(
                    entry.lifecycle,
                    MemoryLifecycle::Confirmed | MemoryLifecycle::Active
                )
            })
            // Preferences have their own array below. Carrying one in both
            // spends the turn's budget twice on the same sentence.
            .filter(|entry| entry.kind != MemoryKind::Preference)
            .filter(|entry| {
                entry.project.as_deref().is_none_or(|project| {
                    include_project_context
                        && selected_project.is_some_and(|selected| {
                            project.eq_ignore_ascii_case(&selected.id)
                                || project.eq_ignore_ascii_case(&selected.name)
                        })
                })
            })
            .collect::<Vec<_>>();
        let recent_memories = memories.iter().take(8).map(conversation_memory).collect();
        let user_preferences = scoped_memory
            .recall_scoped(&ScopedMemoryQuery {
                categories: vec![MemoryCategory::User],
                kinds: vec![MemoryKind::Preference],
                limit: Some(8),
                now_unix_ms: Some(captured_at.unix_ms),
                requester: MemoryRequester::Runtime,
                include_unconfirmed: false,
                allow_sensitive: false,
                allow_external: false,
                ..ScopedMemoryQuery::default()
            })
            .into_iter()
            .filter(|entry| {
                matches!(
                    entry.lifecycle,
                    MemoryLifecycle::Confirmed | MemoryLifecycle::Active
                )
            })
            .filter(|entry| {
                entry.project.as_deref().is_none_or(|project| {
                    include_project_context
                        && selected_project.is_some_and(|selected| {
                            project.eq_ignore_ascii_case(&selected.id)
                                || project.eq_ignore_ascii_case(&selected.name)
                        })
                })
            })
            .take(8)
            .map(|entry| ConversationPreference {
                id: entry.id,
                subject: bounded_context_text(&entry.subject, 200),
                project: entry.project,
                value: bounded_context_text(&entry.content, 600),
                confidence: entry.confidence,
                verification_status: enum_label(&entry.verification_status),
                updated_at_unix_ms: entry.updated_at_unix_ms,
            })
            .collect();

        let current_project = include_project_context
            .then_some(selected_project)
            .flatten()
            .map(|project| ConversationProject {
                id: project.id.clone(),
                name: project.name.clone(),
                status: project.status.clone(),
                owner_agent: String::new(),
                summary: bounded_context_text(&project.summary, 800),
                updated_at_unix_ms: project.updated_at_unix_ms.min(u128::from(u64::MAX)) as u64,
            });

        let thoughts = self
            .domain_state
            .thoughts
            .relevant(&eevee_domains::ThoughtQuery {
                text: prompt.into(),
                workspace_id: self
                    .core_registry
                    .workspaces
                    .active_workspace_id()
                    .map(ToString::to_string),
                project_id: selected_project.map(|project| project.id.clone()),
                include_spoken: false,
                minimum_confidence_basis_points: 0,
                maximum_sensitivity: eevee_domains::ThoughtSensitivity::Private,
                limit: 6,
                now_unix_ms: captured_at.unix_ms,
            })
            .unwrap_or_default()
            .into_iter()
            .map(|thought| ConversationThought {
                id: thought.id,
                workspace_id: thought.workspace_id,
                project_id: thought.project_id,
                subject: bounded_context_text(&thought.subject, 320),
                content: bounded_context_text(&thought.content, 1_200),
                confidence_basis_points: thought.confidence_basis_points,
                status: enum_label(&thought.status),
                interruption_value: enum_label(&thought.interruption_value),
                source_reference: bounded_context_text(&thought.source_reference, 512),
                updated_at_unix_ms: thought.updated_at_unix_ms,
            })
            .collect();

        let conversation_history = self
            .conversation_log
            .iter()
            .filter_map(|entry| {
                let role = match entry.entry_type {
                    ConversationEntryType::User => ConversationRole::User,
                    ConversationEntryType::AdvisoryResponse
                    | ConversationEntryType::Clarification
                    | ConversationEntryType::AgentResult => ConversationRole::Assistant,
                    _ => return None,
                };
                Some(ConversationTurn {
                    id: entry.id.clone(),
                    role,
                    content: bounded_context_text(&entry.message, 1_200),
                    occurred_at_unix_ms: None,
                })
            })
            .rev()
            .take(REPLAYED_CONVERSATION_ENTRIES)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();

        let pending_approvals = self
            .kernel
            .pending_approvals()
            .into_iter()
            .take(12)
            .map(|approval| ConversationApproval {
                id: approval.id.clone(),
                actor: approval.actor.clone(),
                capability: approval.capability.clone(),
                scope: bounded_context_text(&approval.scope, 500),
                reason: bounded_context_text(&approval.reason, 700),
            })
            .collect();

        if !operational_context_requested {
            active_tasks.clear();
        }

        let mut ui_context = self
            .domain_state
            .surfaces
            .states()
            .filter(|state| {
                state.visible
                    || state.focused
                    || !state.selected_object_ids.is_empty()
                    || !state.highlighted_object_ids.is_empty()
            })
            .map(|state| {
                let state_summary = (!state
                    .payload
                    .as_object()
                    .is_some_and(|value| value.is_empty()))
                .then(|| {
                    bounded_context_text(
                        &serde_json::to_string(&state.payload).unwrap_or_default(),
                        2_000,
                    )
                });
                ConversationSurfaceContext {
                    surface_id: state.surface_id.clone(),
                    focused: state.focused,
                    selected_object_ids: state.selected_object_ids.iter().cloned().collect(),
                    highlighted_object_ids: state.highlighted_object_ids.iter().cloned().collect(),
                    state_summary,
                    updated_at_unix_ms: state.updated_at_unix_ms,
                }
            })
            .collect::<Vec<_>>();
        ui_context.sort_by_key(|surface| {
            (
                std::cmp::Reverse(surface.focused),
                std::cmp::Reverse(surface.updated_at_unix_ms),
            )
        });
        ui_context.truncate(6);

        ConversationContext {
            schema_version: 1,
            captured_at,
            intent,
            owner_location: self.owner_location.clone(),
            current_project,
            active_task: active_tasks.first().cloned(),
            active_tasks,
            recent_memories,
            thoughts,
            agent_states: Vec::new(),
            user_preferences,
            conversation_history,
            ambient_context: Vec::new(),
            screen_context: None,
            ui_context,
            active_topic: self.active_topic.clone().filter(|topic| !topic.is_stale()),
            conversation_recall: self.conversation_recall_for(prompt, &local_now),
            pending_approvals: if operational_context_requested {
                pending_approvals
            } else {
                Vec::new()
            },
            current_incidents: Vec::new(),
            todays_accomplishments: Vec::new(),
        }
    }

    /// Retrieve past exchanges, but only for a turn that actually reaches for
    /// them.
    ///
    /// Returns `None` for the overwhelming majority of utterances. That is the
    /// point: "what's up" must not drag three exchanges from March into the
    /// packet and dilute the facts the turn genuinely needs.
    fn conversation_recall_for(
        &self,
        prompt: &str,
        now: &chrono::DateTime<chrono::Local>,
    ) -> Option<ConversationRecall> {
        // Recall over conversation is memory, and the owner's master switch
        // governs it exactly as it governs `MemoryService`.
        if !self.memory.owner_memory_settings().memory_enabled {
            return None;
        }
        let probe = probe_conversation_recall(prompt, now)?;
        let now_unix_ms = now.timestamp_millis().max(0) as u64;
        let hits = self.conversation_archive.search(&ArchiveQuery {
            text: prompt.to_string(),
            window: probe.window.clone(),
            now_unix_ms,
            limit: MAX_RECALLED_EXCHANGES,
        });
        let exchanges = hits
            .into_iter()
            .map(|hit| RecalledExchange {
                id: hit.exchange.id,
                occurred_at_unix_ms: hit.exchange.occurred_at_unix_ms,
                occurred_at_local: local_moment_label(hit.exchange.occurred_at_unix_ms),
                owner_said: bounded_context_text(&hit.exchange.owner_said, RECALLED_TEXT_LIMIT),
                eevee_said: hit
                    .exchange
                    .eevee_said
                    .as_deref()
                    .map(|reply| bounded_context_text(reply, RECALLED_TEXT_LIMIT)),
                matched_terms: hit.matched_terms,
            })
            .collect::<Vec<_>>();

        Some(ConversationRecall {
            cue: probe.cue,
            window: probe.window,
            found_nothing: exchanges.is_empty(),
            exchanges,
        })
    }

    /// Everything said, within retention.
    pub fn conversation_archive(&self) -> &ConversationArchive {
        &self.conversation_archive
    }

    /// Search past conversation directly, outside a turn's context assembly.
    pub fn search_conversation_archive(&self, query: &ArchiveQuery) -> Vec<ArchiveHit> {
        self.conversation_archive.search(query)
    }

    /// Answer a deliberate "what do I know about this" from the model.
    ///
    /// The automatic paths — the two pre-selected arrays in
    /// [`Self::conversation_context_for`], and the recall probe over the
    /// archive — are guesses made from the current utterance before the model
    /// has seen it. They are good guesses and they stay. This is the other
    /// half: the model has read the turn, knows it is missing something
    /// specific, and can name it.
    ///
    /// The executor lives in `apps/desktop`; this is the whole runtime side.
    /// It takes `&mut self` because recall is a use, and `MemoryService`
    /// records use — a memory nobody ever reaches for should look different
    /// from one reached for daily.
    pub fn recall_memory_for_model(
        &mut self,
        request: MemoryRecallRequest,
    ) -> MemoryRecallResponse {
        let settings = self.memory.owner_memory_settings().clone();
        let query = bounded_context_text(&request.query, 500);
        let mut response = MemoryRecallResponse {
            status: "recalled".into(),
            query: query.clone(),
            resolved_window: None,
            memories: Vec::new(),
            exchanges: Vec::new(),
            found_nothing: true,
            memory_disabled: !settings.memory_enabled,
        };
        // "I am not permitted to look" is a different answer from "there is
        // nothing there", and the response carries both so Eevee can say
        // which one it was.
        if !settings.memory_enabled {
            return response;
        }

        let local_now = chrono::Local::now();
        let now_unix_ms = local_now.timestamp_millis().max(0) as u64;
        // Deterministic, on the owner's own clock. The model supplies the
        // words he used; it never decides what they mean.
        let window = request
            .time_expression
            .as_deref()
            .filter(|expression| !expression.trim().is_empty())
            .and_then(|expression| resolve_time_window(expression, &local_now));
        let limit = request
            .limit
            .unwrap_or(8)
            .clamp(1, MODEL_RECALL_MAX_RESULTS);

        if request.scope != MemoryRecallScope::PastConversation {
            let (categories, kinds) = match request.scope {
                MemoryRecallScope::Everything | MemoryRecallScope::PastConversation => {
                    (Vec::new(), Vec::new())
                }
                MemoryRecallScope::Preferences => {
                    (vec![MemoryCategory::User], vec![MemoryKind::Preference])
                }
                MemoryRecallScope::Routines => (
                    vec![MemoryCategory::User, MemoryCategory::Operational],
                    vec![MemoryKind::Routine],
                ),
                MemoryRecallScope::Facts => (
                    vec![MemoryCategory::User, MemoryCategory::Analytical],
                    vec![MemoryKind::Fact],
                ),
                // Not `(Interaction, Decision)`, which is what this used to be
                // and which nothing on the machine can satisfy: no production
                // path writes `MemoryCategory::Interaction`, and
                // `MemoryKind::Decision` is assigned in exactly one derivation
                // that `record_experience` then overwrites. Both halves of the
                // filter matched nothing, so "what did we decide about the
                // roof?" came back as a successful lookup that found nothing —
                // the confident falsehood `found_nothing` exists to prevent —
                // while the decision sat verbatim in the conversation archive
                // the scope did not search.
                //
                // What a decision actually IS here: something he told her to
                // remember, or something the two of them said. So the stored
                // half is unfiltered by category and the archive is searched as
                // well, below.
                MemoryRecallScope::Decisions => (Vec::new(), Vec::new()),
            };
            response.memories = self
                .memory
                .recall_scoped(&ScopedMemoryQuery {
                    query: query.clone(),
                    // No project filter, and the tool no longer offers one.
                    //
                    // It did, and it silently zeroed every lookup that used it.
                    // `capture_owner_memory` — the ONLY production writer of
                    // owner memory — hardcodes `project: None`, so the filter
                    // admitted exactly one value, "Eevee", which selects only
                    // internal agent-failure records. He says "what did I tell
                    // you about the KAIRA launch?", the model reasonably fills
                    // in `project: "KAIRA"` because the field was there, and a
                    // fact he explicitly asked her to remember came back as
                    // nothing on record.
                    project_id: None,
                    categories,
                    kinds,
                    limit: Some(limit),
                    since_unix_ms: window.as_ref().map(|window| window.start_unix_ms),
                    now_unix_ms: Some(now_unix_ms),
                    requester: MemoryRequester::Runtime,
                    include_unconfirmed: false,
                    // Both gated by the owner's settings inside
                    // `scoped_recall_allowed` as well; asking for them here
                    // only means "do not withhold what he has allowed".
                    allow_sensitive: settings.allow_sensitive_recall,
                    allow_external: settings.allow_external_recall,
                    ..ScopedMemoryQuery::default()
                })
                .into_iter()
                // `since_unix_ms` bounds the start of the span; the end has to
                // be applied here or "last Tuesday" would return everything
                // since last Tuesday.
                .filter(|entry| {
                    window
                        .as_ref()
                        .is_none_or(|window| entry.updated_at_unix_ms < window.end_unix_ms)
                })
                .map(|entry| RecalledMemory {
                    id: entry.id,
                    kind: entry.kind,
                    subject: bounded_context_text(&entry.subject, 200),
                    project: entry.project,
                    content: bounded_context_text(&entry.content, 700),
                    confidence: entry.confidence,
                    lifecycle: entry.lifecycle,
                    source: entry.source,
                    recorded_at_unix_ms: entry.updated_at_unix_ms,
                    recorded_at_local: local_moment_label(entry.updated_at_unix_ms),
                })
                .collect();
        }

        // "Decisions" reads the archive too, because that is where a decision
        // he and Eevee reached out loud actually lives — nothing writes one to
        // the memory store as a decision.
        if matches!(
            request.scope,
            MemoryRecallScope::Everything
                | MemoryRecallScope::PastConversation
                | MemoryRecallScope::Decisions
        ) {
            response.exchanges = self
                .conversation_archive
                .search(&ArchiveQuery {
                    text: query,
                    window: window.clone(),
                    now_unix_ms,
                    limit: limit.min(MAX_RECALLED_EXCHANGES),
                })
                .into_iter()
                .map(|hit| RecalledExchange {
                    id: hit.exchange.id,
                    occurred_at_unix_ms: hit.exchange.occurred_at_unix_ms,
                    occurred_at_local: local_moment_label(hit.exchange.occurred_at_unix_ms),
                    owner_said: bounded_context_text(&hit.exchange.owner_said, RECALLED_TEXT_LIMIT),
                    eevee_said: hit
                        .exchange
                        .eevee_said
                        .as_deref()
                        .map(|reply| bounded_context_text(reply, RECALLED_TEXT_LIMIT)),
                    matched_terms: hit.matched_terms,
                })
                .collect();
        }

        response.resolved_window = window;
        response.found_nothing = response.memories.is_empty() && response.exchanges.is_empty();
        response
    }

    /// Resolve a spoken time expression against the owner's own clock.
    pub fn resolve_conversation_time_window(&self, utterance: &str) -> Option<TimeWindow> {
        resolve_time_window(utterance, &chrono::Local::now())
    }

    /// Adopt the archive read back from durable storage at startup.
    /// Everything she and he have actually said, for the transcript panel.
    ///
    /// `conversation_log` cannot serve this: it is trimmed to the model's
    /// replay budget, so reading it gave him twenty exchanges and called it
    /// his history.
    pub fn conversation_archive_exchanges(&self) -> &[ArchivedExchange] {
        self.conversation_archive.exchanges()
    }

    pub fn restore_conversation_archive(&mut self, exchanges: Vec<ArchivedExchange>) {
        self.conversation_archive.restore(exchanges, now_unix_ms());
    }

    /// Give back a write durable storage could not accept, so it is retried.
    pub fn return_conversation_archive_write(&mut self, write: ConversationArchiveWrite) {
        self.conversation_archive.return_write(write);
    }

    /// The outstanding durable change, handed over exactly once.
    ///
    /// Kept separate from `persisted_state`, which rewrites every table on
    /// every save. The archive is append-only and unbounded in principle, so
    /// rewriting it on each exchange would make writes grow with history.
    pub fn take_conversation_archive_write(&mut self) -> Option<ConversationArchiveWrite> {
        self.conversation_archive.take_write()
    }

    /// The oldest instant durable storage should still keep.
    pub fn conversation_archive_retention_floor() -> u64 {
        ConversationArchive::retention_floor(now_unix_ms())
    }

    pub fn conversation_context(&self) -> ConversationContext {
        self.conversation_context_for("")
    }

    /// Build the complete, provider-neutral request expected by the future
    /// Realtime adapter. Runtime supplies facts; the conversation engine owns
    /// every user-facing word.
    pub fn conversation_request(&self, utterance: impl Into<String>) -> ConversationRequest {
        let utterance = utterance.into();
        let intent = ConversationIntent::classify(&utterance);
        ConversationRequest {
            intent,
            // Rotated by utterance length so a repeated question does not get
            // the identical nudge every time; the set is small and the pool is
            // not, so this simply keeps it from wearing a groove.
            voice_hint: crate::voice_corpus::exemplars_for_intent(intent, utterance.len() as u64),
            owner: eevee_owner_profile(),
            personality: eevee_personality_definition(),
            context: self.conversation_context_for(&utterance),
            utterance,
        }
    }
    pub fn start() -> Self {
        Self::start_with_persisted_state(None)
    }

    pub fn start_with_persisted_state(restored: Option<PersistedRuntimeState>) -> Self {
        Self::start_as_build(restored, relaunch::BuildIdentity::current())
    }

    /// Start while preserving jobs that have recognizable but unreadable
    /// durable completion evidence.
    ///
    /// Corruption is not evidence that a worker died. The desktop supplies the
    /// job ids encoded in malformed sidecar filenames so startup and the
    /// mid-session reaper both fail closed until the evidence can be repaired.
    pub fn start_with_persisted_state_preserving_deputies(
        restored: Option<PersistedRuntimeState>,
        protected_deputy_ids: HashSet<String>,
        retryable_deputy_ids: HashSet<String>,
    ) -> Self {
        Self::start_as_build_with_protected_deputies(
            restored,
            relaunch::BuildIdentity::current(),
            protected_deputy_ids,
            Some(retryable_deputy_ids),
        )
    }

    /// The same start, told which build it is.
    ///
    /// Split out so a test can be two different builds of Eevee in a row, which
    /// is the whole event this exists to detect and is otherwise unreachable
    /// from inside one test binary.
    pub fn start_as_build(
        restored: Option<PersistedRuntimeState>,
        current_build: Option<relaunch::BuildIdentity>,
    ) -> Self {
        Self::start_as_build_with_protected_deputies(restored, current_build, HashSet::new(), None)
    }

    fn start_as_build_with_protected_deputies(
        restored: Option<PersistedRuntimeState>,
        current_build: Option<relaunch::BuildIdentity>,
        protected_deputy_ids: HashSet<String>,
        retryable_deputy_ids: Option<HashSet<String>>,
    ) -> Self {
        let mut runtime = Self {
            current_build,
            ..Default::default()
        };
        if let Some(restored) = restored {
            runtime.restore_persisted_state_with_protected_deputies(
                restored,
                &protected_deputy_ids,
                retryable_deputy_ids.as_ref(),
            );
        }
        if let Err(error) = runtime.ensure_builtin_domain_assets(now_unix_ms()) {
            runtime.status = RuntimeStatus::Degraded(error.clone());
            runtime.latest_event_summary = format!("Built-in domain registration failed: {error}");
        }
        if let Err(error) = runtime.ensure_builtin_capabilities(now_unix_ms()) {
            runtime.status = RuntimeStatus::Degraded(error.clone());
            runtime.latest_event_summary =
                format!("Built-in capability registration failed: {error}");
        }
        if let Err(error) = runtime.recover_stranded_capability_executions_after_restart() {
            runtime.status = RuntimeStatus::Degraded(error.clone());
            runtime.latest_event_summary =
                format!("Capability restart reconciliation failed: {error}");
        }
        let startup_event =
            if runtime.application_state.snapshot().state == EeveeApplicationState::Sleeping {
                EeveeStateEvent::WakeRequested
            } else {
                EeveeStateEvent::Boot
            };
        let _ = runtime.transition_application_state(startup_event, "Eevee process started");
        let correlation_id = CorrelationId::new("runtime-startup");

        runtime.record(EventEnvelope::new(
            EventPayload::Domain(DomainEvent::RuntimeStarted),
            "runtime",
            "eevee-runtime",
            correlation_id.clone(),
        ));
        runtime.record(EventEnvelope::new(
            EventPayload::Audit(AuditEvent::RuntimeBootRecorded),
            "runtime",
            "eevee-runtime",
            correlation_id.clone(),
        ));

        for event in runtime.kernel.start(correlation_id.clone()) {
            runtime.record(event);
        }

        if !matches!(runtime.status, RuntimeStatus::Degraded(_))
            && let Err(error) = runtime.tick_scheduling_at(now_unix_ms())
        {
            runtime.status = RuntimeStatus::Degraded(error.clone());
            runtime.latest_event_summary = format!("Scheduler startup failed: {error}");
        }

        if !matches!(runtime.status, RuntimeStatus::Degraded(_)) {
            runtime.status = RuntimeStatus::Ready;
        }
        let _ = runtime.transition_application_state(
            EeveeStateEvent::RuntimeReady,
            "Rust runtime, database, and kernel are ready",
        );
        let _ = runtime.transition_application_state(
            EeveeStateEvent::GreetingFinished,
            "startup greeting projected",
        );
        runtime.record(EventEnvelope::new(
            EventPayload::Projection(ProjectionEvent::RuntimeHealthChanged {
                status: runtime.status_label().to_string(),
            }),
            "runtime",
            "eevee-runtime",
            correlation_id.clone(),
        ));
        runtime.record(EventEnvelope::new(
            EventPayload::Projection(ProjectionEvent::MissionControlUpdated),
            "runtime",
            "eevee-runtime",
            correlation_id,
        ));

        runtime.session_manager.update_report(
            runtime.active_tasks.len(),
            runtime.kernel.pending_approvals().len(),
            runtime.status_label(),
        );

        runtime
    }

    pub fn persisted_state(&self) -> PersistedRuntimeState {
        PersistedRuntimeState {
            snapshot_revision: self.snapshot_revision,
            supervision: self.supervision.clone(),
            memory: self.memory.clone(),
            application_state: Some(self.application_state.snapshot().state),
            owner_location: self.owner_location.clone(),
            reminders: self.reminders.clone(),
            deputies: self.deputies.clone(),
            initiative: self.initiative.clone(),
            // Written on every save, so whatever build is running last is the
            // one the next start compares against.
            last_build: self.current_build.clone(),
            current_project_id: self.current_project_id.clone(),
            core_registry: self.core_registry.clone(),
            domain_state: self.domain_state.clone(),
            goal_execution: self.goal_execution.clone(),
            recommendations: self.recommendations.clone(),
            analytics: self.analytics.clone(),
            scheduling: self.scheduling.clone(),
            agent_execution: self.agent_execution.clone(),
            conversation_log: self.conversation_log.clone(),
            recent_activity: self.recent_activity.clone(),
            task_history: self.active_tasks.clone(),
            approval_history: self.kernel.approval_history().to_vec(),
            session_reports: self.session_reports.clone(),
            sessions: self.session_manager.persistable_sessions(),
            latest_event_summary: Some(self.latest_event_summary.clone()),
            projects: self.projects.clone(),
            agent_reports: self.agent_reports.clone(),
        }
    }

    pub fn agent_execution_coordinator(&self) -> &AgentExecutionCoordinator {
        &self.agent_execution
    }

    pub fn enqueue_agent_execution(
        &mut self,
        execution_id: eevee_actions::AgentExecutionId,
        task: eevee_actions::AgentTask,
        now_unix_ms: u64,
    ) -> Result<AgentExecutionUiProjection, AgentExecutionError> {
        let record = self
            .agent_execution
            .service_mut()
            .enqueue(execution_id, task, now_unix_ms)?
            .clone();
        self.record_agent_execution_transition(&record, "enqueued", now_unix_ms)?;
        Ok(AgentExecutionUiProjection::from(&record))
    }

    pub fn request_agent_execution_approval(
        &mut self,
        execution_id: &eevee_actions::AgentExecutionId,
        now_unix_ms: u64,
    ) -> Result<String, AgentExecutionError> {
        let record = self
            .agent_execution
            .service()
            .execution(execution_id)?
            .clone();
        if record.status != eevee_actions::AgentExecutionStatus::AwaitingApproval {
            return Err(AgentExecutionError::InvalidTransition(format!(
                "Execution '{}' is not awaiting approval",
                record.id
            )));
        }
        let expected_digest = agent_approval_action_digest(&record.task);
        if let Some(existing) = self.kernel.approval_history().iter().find(|approval| {
            approval.status == ApprovalStatus::Pending
                && approval.binding.as_ref().is_some_and(|binding| {
                    binding.tool_invocation_id == execution_id.as_str()
                        && binding.action_digest == expected_digest
                        && binding.expires_at_unix_ms > now_unix_ms
                })
        }) {
            return Ok(existing.id.clone());
        }

        let request = canonical_agent_approval_request(execution_id, &record.task, now_unix_ms)?;
        let correlation_id =
            CorrelationId::new(format!("agent-execution-{execution_id}-approval-request"));
        let (approval, events) = self
            .kernel
            .request_bound_capability(request, correlation_id.clone())
            .map_err(AgentExecutionError::ApprovalMismatch)?;
        self.session_manager.count_approval_requested();
        for event in events {
            self.record(event);
        }
        let binding = approval.binding.as_ref().ok_or_else(|| {
            AgentExecutionError::ApprovalMismatch(
                "Kernel omitted the exact agent approval binding".into(),
            )
        })?;
        self.record(EventEnvelope::new(
            EventPayload::Audit(AuditEvent::BoundApprovalRecorded {
                approval_id: approval.id.clone(),
                goal_id: record.task.goal_id.to_string(),
                action_digest: binding.action_digest.clone(),
                expires_at_unix_ms: binding.expires_at_unix_ms,
            }),
            "eevee-kernel",
            "eevee-agent-execution",
            correlation_id,
        ));
        self.record_agent_execution_transition(&record, "approval_requested", now_unix_ms)?;
        Ok(approval.id)
    }

    pub fn resolve_agent_execution_approval(
        &mut self,
        execution_id: &eevee_actions::AgentExecutionId,
        approval_id: &str,
        approved: bool,
        approving_party: &str,
        now_unix_ms: u64,
    ) -> Result<AgentExecutionUiProjection, AgentExecutionError> {
        let record = self
            .agent_execution
            .service()
            .execution(execution_id)?
            .clone();
        let expected_digest = agent_approval_action_digest(&record.task);
        let approval = self
            .kernel
            .approval_history()
            .iter()
            .find(|approval| approval.id == approval_id)
            .ok_or_else(|| {
                AgentExecutionError::ApprovalMismatch(format!(
                    "Approval '{approval_id}' was not found"
                ))
            })?;
        let binding = approval.binding.as_ref().ok_or_else(|| {
            AgentExecutionError::ApprovalMismatch(
                "Legacy approval cannot authorize an agent execution".into(),
            )
        })?;
        if binding.tool_invocation_id != execution_id.as_str()
            || binding.goal_id != record.task.goal_id.as_str()
            || binding.step_id != record.task.step_id.as_str()
            || binding.action_digest != expected_digest
            || binding.idempotency_key != record.task.idempotency_key
        {
            return Err(AgentExecutionError::ApprovalMismatch(
                "Approval is bound to a different typed agent action".into(),
            ));
        }
        let correlation_id = CorrelationId::new(format!(
            "agent-execution-{execution_id}-approval-resolution"
        ));
        let events = self
            .kernel
            .resolve_approval_as(
                approval_id,
                approved,
                approving_party,
                now_unix_ms,
                correlation_id,
            )
            .map_err(AgentExecutionError::ApprovalMismatch)?;
        self.session_manager.count_approval_resolved();
        for event in events {
            self.record(event);
        }

        let record = if approved {
            record
        } else {
            self.agent_execution
                .service_mut()
                .block(
                    execution_id,
                    eevee_actions::AgentExecutionBlocker {
                        code: "approval_denied".into(),
                        message: "The owner denied the exact agent execution".into(),
                        smallest_owner_action: None,
                        recorded_at_unix_ms: now_unix_ms,
                    },
                    now_unix_ms,
                )?
                .clone()
        };
        self.record_agent_execution_transition(
            &record,
            if approved {
                "approval_granted"
            } else {
                "approval_denied"
            },
            now_unix_ms,
        )?;
        Ok(AgentExecutionUiProjection::from(&record))
    }

    pub fn start_agent_execution(
        &mut self,
        execution_id: &eevee_actions::AgentExecutionId,
        attempt_id: eevee_actions::AgentExecutionAttemptId,
        approval_id: Option<&str>,
        now_unix_ms: u64,
    ) -> Result<AgentExecutionUiProjection, AgentExecutionError> {
        let record = self
            .agent_execution
            .service_mut()
            .start(
                execution_id,
                attempt_id,
                now_unix_ms,
                &self.kernel,
                approval_id,
            )?
            .clone();
        self.record_agent_execution_transition(&record, "started", now_unix_ms)?;
        Ok(AgentExecutionUiProjection::from(&record))
    }

    pub fn record_agent_execution_usage(
        &mut self,
        execution_id: &eevee_actions::AgentExecutionId,
        usage: eevee_actions::AgentResourceUsage,
        now_unix_ms: u64,
    ) -> Result<AgentExecutionUiProjection, AgentExecutionError> {
        let record = self
            .agent_execution
            .service_mut()
            .record_usage(execution_id, usage, now_unix_ms)?
            .clone();
        self.record_agent_execution_transition(&record, "usage_recorded", now_unix_ms)?;
        Ok(AgentExecutionUiProjection::from(&record))
    }

    pub fn record_agent_execution_result(
        &mut self,
        execution_id: &eevee_actions::AgentExecutionId,
        result: eevee_actions::AgentWorkerResult,
        now_unix_ms: u64,
    ) -> Result<AgentExecutionUiProjection, AgentExecutionError> {
        let record = self
            .agent_execution
            .service_mut()
            .record_worker_result(execution_id, result, now_unix_ms)?
            .clone();
        self.record_agent_execution_transition(&record, "worker_result_recorded", now_unix_ms)?;
        Ok(AgentExecutionUiProjection::from(&record))
    }

    pub fn complete_agent_execution_verification(
        &mut self,
        execution_id: &eevee_actions::AgentExecutionId,
        evidence: Vec<eevee_actions::EvidenceRecord>,
        now_unix_ms: u64,
    ) -> Result<AgentExecutionUiProjection, AgentExecutionError> {
        let record = self
            .agent_execution
            .service_mut()
            .complete_verification(execution_id, evidence, now_unix_ms, &mut self.kernel)?
            .clone();
        let event_code = if record.status == eevee_actions::AgentExecutionStatus::Completed {
            "verification_completed"
        } else {
            "verification_failed"
        };
        self.record_agent_execution_transition(&record, event_code, now_unix_ms)?;
        Ok(AgentExecutionUiProjection::from(&record))
    }

    pub fn fail_agent_execution(
        &mut self,
        execution_id: &eevee_actions::AgentExecutionId,
        failure: eevee_actions::AgentExecutionFailure,
        now_unix_ms: u64,
    ) -> Result<AgentExecutionUiProjection, AgentExecutionError> {
        let record = self
            .agent_execution
            .service_mut()
            .fail(execution_id, failure, now_unix_ms)?
            .clone();
        self.record_agent_execution_transition(&record, "failed", now_unix_ms)?;
        Ok(AgentExecutionUiProjection::from(&record))
    }

    pub fn block_agent_execution(
        &mut self,
        execution_id: &eevee_actions::AgentExecutionId,
        blocker: eevee_actions::AgentExecutionBlocker,
        now_unix_ms: u64,
    ) -> Result<AgentExecutionUiProjection, AgentExecutionError> {
        let record = self
            .agent_execution
            .service_mut()
            .block(execution_id, blocker, now_unix_ms)?
            .clone();
        self.record_agent_execution_transition(&record, "blocked", now_unix_ms)?;
        Ok(AgentExecutionUiProjection::from(&record))
    }

    pub fn cancel_agent_execution(
        &mut self,
        execution_id: &eevee_actions::AgentExecutionId,
        reason: &str,
        now_unix_ms: u64,
    ) -> Result<AgentExecutionUiProjection, AgentExecutionError> {
        let record = self
            .agent_execution
            .service_mut()
            .cancel(execution_id, reason, now_unix_ms)?
            .clone();
        self.record_agent_execution_transition(&record, "cancelled", now_unix_ms)?;
        Ok(AgentExecutionUiProjection::from(&record))
    }

    pub fn prepare_agent_execution_retry(
        &mut self,
        execution_id: &eevee_actions::AgentExecutionId,
        request: AgentRetryRequest,
    ) -> Result<AgentExecutionUiProjection, AgentExecutionError> {
        let now_unix_ms = request.changed_at_unix_ms;
        let record = self
            .agent_execution
            .service_mut()
            .prepare_retry(execution_id, request)?
            .clone();
        self.record_agent_execution_transition(&record, "retry_prepared", now_unix_ms)?;
        Ok(AgentExecutionUiProjection::from(&record))
    }

    pub fn enforce_agent_execution_timeouts_at(
        &mut self,
        now_unix_ms: u64,
    ) -> Result<Vec<eevee_actions::AgentExecutionId>, AgentExecutionError> {
        let timed_out = self
            .agent_execution
            .service_mut()
            .enforce_timeouts(now_unix_ms)?;
        for execution_id in &timed_out {
            let record = self
                .agent_execution
                .service()
                .execution(execution_id)?
                .clone();
            self.record_agent_execution_transition(&record, "timed_out", now_unix_ms)?;
        }
        Ok(timed_out)
    }

    pub fn scheduling_service(&self) -> &SchedulingService {
        &self.scheduling
    }

    /// Replace the scheduler's durable state after a bounded in-process worker
    /// cycle. The desktop scheduler executes against an isolated clone so the
    /// goal executor can borrow the runtime independently, then commits the
    /// validated scheduler state through this single boundary.
    pub fn replace_scheduling_service(
        &mut self,
        scheduling: SchedulingService,
        now_unix_ms: u64,
    ) -> Result<(), String> {
        if now_unix_ms == 0 {
            return Err("Scheduling replacement requires a timestamp".into());
        }
        scheduling.validate().map_err(|error| error.to_string())?;
        self.scheduling = scheduling;
        self.record_scheduling_projection(CorrelationId::new(format!(
            "scheduler-in-process-{now_unix_ms}"
        )));
        Ok(())
    }

    pub fn create_schedule_at(
        &mut self,
        request: CreateScheduleRequest,
        now_unix_ms: u64,
    ) -> Result<eevee_actions::ScheduleId, String> {
        let schedule = self
            .scheduling
            .create_schedule(request, &self.tool_registry, now_unix_ms)
            .map_err(|error| error.to_string())?
            .clone();
        let correlation_id =
            CorrelationId::new(format!("schedule-{}-created", schedule.id.as_str()));
        self.record(EventEnvelope::new(
            EventPayload::Domain(DomainEvent::ScheduleCreated {
                schedule_id: schedule.id.to_string(),
                goal_id: schedule.goal_id.to_string(),
                automatic: schedule.action.may_execute_automatically(),
            }),
            "eevee-scheduler",
            "eevee-runtime",
            correlation_id.clone(),
        ));
        self.record(EventEnvelope::new(
            EventPayload::Audit(AuditEvent::ScheduledActionBound {
                schedule_id: schedule.id.to_string(),
                job_id: None,
                goal_id: schedule.goal_id.to_string(),
                tool_id: schedule.action.tool_id.clone(),
                action_digest: schedule.action.action_digest.clone(),
                requires_approval: !schedule.action.may_execute_automatically(),
            }),
            "eevee-scheduler",
            "eevee-runtime",
            correlation_id.clone(),
        ));
        self.record_scheduling_projection(correlation_id);
        Ok(schedule.id)
    }

    pub fn tick_scheduling_at(&mut self, now_unix_ms: u64) -> Result<SchedulerTickResult, String> {
        let result = self
            .scheduling
            .tick(now_unix_ms)
            .map_err(|error| error.to_string())?;
        let correlation_id = CorrelationId::new(format!("scheduler-tick-{now_unix_ms}"));
        let created_jobs = result
            .created_job_ids
            .iter()
            .filter_map(|job_id| self.scheduling.job(job_id).ok().cloned())
            .collect::<Vec<_>>();
        for job in created_jobs {
            self.record(EventEnvelope::new(
                EventPayload::Domain(DomainEvent::ScheduledJobStatusChanged {
                    schedule_id: job.schedule_id.to_string(),
                    job_id: job.id.to_string(),
                    status: enum_label(&job.status),
                }),
                "eevee-scheduler",
                "eevee-runtime",
                correlation_id.clone(),
            ));
            self.record(EventEnvelope::new(
                EventPayload::Audit(AuditEvent::ScheduledActionBound {
                    schedule_id: job.schedule_id.to_string(),
                    job_id: Some(job.id.to_string()),
                    goal_id: job.goal_id.to_string(),
                    tool_id: job.action.tool_id.clone(),
                    action_digest: job.action.action_digest.clone(),
                    requires_approval: !job.action.may_execute_automatically(),
                }),
                "eevee-scheduler",
                "eevee-runtime",
                correlation_id.clone(),
            ));
        }
        self.record(EventEnvelope::new(
            EventPayload::Domain(DomainEvent::SchedulerTickCompleted {
                created_jobs: result.created_job_ids.len(),
                skipped_occurrences: result.skipped_occurrences,
                next_wake_at_unix_ms: result.wake_plan.wake_at_unix_ms,
            }),
            "eevee-scheduler",
            "eevee-runtime",
            correlation_id.clone(),
        ));
        self.record_scheduling_projection(correlation_id);
        Ok(result)
    }

    pub fn claim_scheduled_job_at(
        &mut self,
        job_id: &eevee_actions::ScheduledJobId,
        approval_id: Option<&str>,
        approach_fingerprint: impl Into<String>,
        now_unix_ms: u64,
    ) -> Result<ScheduledDispatch, String> {
        let approval = approval_id
            .map(|approval_id| {
                self.kernel
                    .approval_history()
                    .iter()
                    .find(|approval| approval.id == approval_id)
                    .cloned()
                    .ok_or_else(|| format!("Approval '{approval_id}' was not found"))
            })
            .transpose()?;
        let previous_status = self
            .scheduling
            .job(job_id)
            .map(|job| job.status)
            .map_err(|error| error.to_string())?;
        let result = self.scheduling.claim_job(
            job_id,
            &self.tool_registry,
            approval.as_ref(),
            approach_fingerprint,
            now_unix_ms,
        );
        let current = self.scheduling.job(job_id).ok().cloned();
        let correlation_id = CorrelationId::new(format!("scheduled-job-{job_id}-claim"));
        if let Some(job) = current.as_ref()
            && job.status != previous_status
        {
            self.record_scheduled_job_metadata(job, correlation_id.clone());
        }
        match result {
            Ok(dispatch) => {
                if let Some(job) = current {
                    self.record(EventEnvelope::new(
                        EventPayload::Audit(AuditEvent::ScheduledActionBound {
                            schedule_id: job.schedule_id.to_string(),
                            job_id: Some(job.id.to_string()),
                            goal_id: job.goal_id.to_string(),
                            tool_id: job.action.tool_id.clone(),
                            action_digest: job.action.action_digest.clone(),
                            requires_approval: !job.action.may_execute_automatically(),
                        }),
                        "eevee-scheduler",
                        "eevee-runtime",
                        correlation_id.clone(),
                    ));
                }
                self.record_scheduling_projection(correlation_id);
                Ok(dispatch)
            }
            Err(error) => {
                if current.is_some_and(|job| job.status != previous_status) {
                    self.record_scheduling_projection(correlation_id);
                }
                Err(error.to_string())
            }
        }
    }

    pub fn record_scheduled_execution_succeeded_at(
        &mut self,
        job_id: &eevee_actions::ScheduledJobId,
        receipt: eevee_actions::ScheduledExecutionReceipt,
        audit_reference: impl Into<String>,
        now_unix_ms: u64,
    ) -> Result<(), String> {
        self.scheduling
            .record_execution_succeeded(job_id, receipt, audit_reference, now_unix_ms)
            .map_err(|error| error.to_string())?;
        self.record_scheduled_job_transition(job_id, "execution_succeeded");
        Ok(())
    }

    pub fn record_scheduled_execution_failure_at(
        &mut self,
        job_id: &eevee_actions::ScheduledJobId,
        receipt: eevee_actions::ScheduledExecutionReceipt,
        failure: eevee_actions::ScheduledFailure,
        audit_reference: impl Into<String>,
        now_unix_ms: u64,
    ) -> Result<(), String> {
        self.scheduling
            .record_execution_failure(job_id, receipt, failure, audit_reference, now_unix_ms)
            .map_err(|error| error.to_string())?;
        self.record_scheduled_job_transition(job_id, "execution_failed");
        Ok(())
    }

    pub fn record_scheduled_timeout_at(
        &mut self,
        job_id: &eevee_actions::ScheduledJobId,
        failure: eevee_actions::ScheduledFailure,
        audit_reference: impl Into<String>,
        now_unix_ms: u64,
    ) -> Result<(), String> {
        self.scheduling
            .record_timeout(job_id, failure, audit_reference, now_unix_ms)
            .map_err(|error| error.to_string())?;
        self.record_scheduled_job_transition(job_id, "execution_timed_out");
        Ok(())
    }

    pub fn record_scheduled_verification_at(
        &mut self,
        job_id: &eevee_actions::ScheduledJobId,
        receipt: eevee_actions::ScheduledVerificationReceipt,
        audit_reference: impl Into<String>,
        now_unix_ms: u64,
    ) -> Result<(), String> {
        self.scheduling
            .record_verification(job_id, receipt, audit_reference, now_unix_ms)
            .map_err(|error| error.to_string())?;
        self.record_scheduled_job_transition(job_id, "verification_recorded");
        Ok(())
    }

    pub fn prepare_scheduled_retry_at(
        &mut self,
        job_id: &eevee_actions::ScheduledJobId,
        new_approach_fingerprint: impl Into<String>,
        material_change_description: impl Into<String>,
        now_unix_ms: u64,
    ) -> Result<(), String> {
        self.scheduling
            .prepare_retry(
                job_id,
                new_approach_fingerprint,
                material_change_description,
                now_unix_ms,
            )
            .map_err(|error| error.to_string())?;
        self.record_scheduled_job_transition(job_id, "retry_prepared");
        Ok(())
    }

    pub fn cancel_schedule_at(
        &mut self,
        schedule_id: &eevee_actions::ScheduleId,
        now_unix_ms: u64,
    ) -> Result<(), String> {
        self.scheduling
            .cancel_schedule(schedule_id, now_unix_ms)
            .map_err(|error| error.to_string())?;
        let correlation_id = CorrelationId::new(format!("schedule-{schedule_id}-cancelled"));
        self.record(EventEnvelope::new(
            EventPayload::Domain(DomainEvent::ScheduleCancelled {
                schedule_id: schedule_id.to_string(),
            }),
            "eevee-scheduler",
            "eevee-runtime",
            correlation_id.clone(),
        ));
        self.record_scheduling_projection(correlation_id);
        Ok(())
    }

    pub fn cancel_scheduled_job_at(
        &mut self,
        job_id: &eevee_actions::ScheduledJobId,
        now_unix_ms: u64,
    ) -> Result<(), String> {
        self.scheduling
            .cancel_job(job_id, now_unix_ms)
            .map_err(|error| error.to_string())?;
        self.record_scheduled_job_transition(job_id, "job_cancelled");
        Ok(())
    }

    fn recover_scheduling_after_restart(&mut self, now_unix_ms: u64) -> Result<(), String> {
        self.scheduling
            .validate()
            .map_err(|error| error.to_string())?;
        let report = self
            .scheduling
            .recover_after_restart(now_unix_ms)
            .map_err(|error| error.to_string())?;
        let decisions = [
            ("resume_automatically", report.resumable_job_ids),
            ("verify_before_resume", report.verification_job_ids),
            ("renew_approval", report.renewed_approval_job_ids),
            ("stale_not_resumed", report.stale_job_ids),
        ];
        for (disposition, job_ids) in decisions {
            for job_id in job_ids {
                let Some(job) = self.scheduling.job(&job_id).ok().cloned() else {
                    continue;
                };
                let correlation_id = CorrelationId::new(format!("scheduled-job-{job_id}-recovery"));
                self.record(EventEnvelope::new(
                    EventPayload::Audit(AuditEvent::ScheduleRecoveryDecision {
                        schedule_id: job.schedule_id.to_string(),
                        job_id: job.id.to_string(),
                        disposition: disposition.into(),
                    }),
                    "eevee-scheduler",
                    "eevee-runtime",
                    correlation_id.clone(),
                ));
                self.record_scheduled_job_metadata(&job, correlation_id);
            }
        }
        Ok(())
    }

    fn record_scheduled_job_transition(
        &mut self,
        job_id: &eevee_actions::ScheduledJobId,
        transition: &str,
    ) {
        let Some(job) = self.scheduling.job(job_id).ok().cloned() else {
            return;
        };
        let correlation_id = CorrelationId::new(format!("scheduled-job-{job_id}-{transition}"));
        self.record_scheduled_job_metadata(&job, correlation_id.clone());
        self.record_scheduling_projection(correlation_id);
    }

    fn record_scheduled_job_metadata(
        &mut self,
        job: &eevee_actions::ScheduledJob,
        correlation_id: CorrelationId,
    ) {
        self.record(EventEnvelope::new(
            EventPayload::Domain(DomainEvent::ScheduledJobStatusChanged {
                schedule_id: job.schedule_id.to_string(),
                job_id: job.id.to_string(),
                status: enum_label(&job.status),
            }),
            "eevee-scheduler",
            "eevee-runtime",
            correlation_id.clone(),
        ));
        if let Some(attempt) = job.attempts.last() {
            self.record(EventEnvelope::new(
                EventPayload::Audit(AuditEvent::ScheduledAttemptRecorded {
                    schedule_id: job.schedule_id.to_string(),
                    job_id: job.id.to_string(),
                    attempt_id: attempt.id.to_string(),
                    status: enum_label(&attempt.status),
                    evidence_count: job.evidence_references.len(),
                }),
                "eevee-scheduler",
                "eevee-runtime",
                correlation_id,
            ));
        }
    }

    fn record_scheduling_projection(&mut self, correlation_id: CorrelationId) {
        self.record(EventEnvelope::new(
            EventPayload::Projection(ProjectionEvent::SchedulingChanged),
            "eevee-scheduler",
            "eevee-runtime",
            correlation_id.clone(),
        ));
        self.record(EventEnvelope::new(
            EventPayload::Projection(ProjectionEvent::MissionControlUpdated),
            "eevee-scheduler",
            "eevee-runtime",
            correlation_id,
        ));
    }

    pub fn owner_location(&self) -> Option<&str> {
        self.owner_location.as_deref()
    }

    /// Records what the owner is looking at, so a follow-up has an antecedent.
    ///
    /// The Presentation Engine calls this when it raises a subject — a
    /// briefing story it has started narrating, a place it has flown the map
    /// to. It is a report of an observed fact, not the model deciding what the
    /// subject is: the runtime owns the state and the model only reads it.
    /// Setting a topic resets its age; passing `None` clears it outright,
    /// which is what leaving a surface should do.
    pub fn set_active_topic(&mut self, topic: Option<TopicRef>) {
        self.active_topic = topic;
    }

    pub fn active_topic(&self) -> Option<&TopicRef> {
        self.active_topic.as_ref()
    }

    /// Ages the topic by one owner turn and drops it once it is stale.
    ///
    /// Called on the turn path rather than on a timer: what matters is how
    /// many things have been said since, not how many seconds have passed —
    /// a topic survives a long pause perfectly well, and does not survive the
    /// owner talking about three other things.
    fn age_active_topic(&mut self) {
        let Some(topic) = self.active_topic.as_mut() else {
            return;
        };
        topic.turns_since_reference = topic.turns_since_reference.saturating_add(1);
        if topic.is_stale() {
            self.active_topic = None;
        }
    }

    pub fn set_current_project(&mut self, project_id: Option<String>) -> Result<(), String> {
        if let Some(project_id) = project_id.as_deref()
            && !self.projects.iter().any(|project| project.id == project_id)
        {
            return Err(format!("Unknown project '{project_id}'"));
        }
        let now = now_unix_ms();
        core_registry::import_legacy_projects(
            &mut self.core_registry,
            &self.projects,
            project_id.as_deref(),
            now,
        )?;
        if project_id.is_none() {
            self.core_registry
                .workspaces
                .set_active_project(None, now)?;
            self.core_registry.refresh_updated_at();
        }
        self.current_project_id = project_id;
        self.snapshot_revision = self.snapshot_revision.saturating_add(1);
        Ok(())
    }

    pub fn core_registry_state(&self) -> &core_registry::CoreRegistryState {
        &self.core_registry
    }

    pub fn register_capability(
        &mut self,
        definition: core_registry::CapabilityDefinition,
        availability: core_registry::CapabilityAvailability,
        now_unix_ms: u64,
    ) -> Result<core_registry::RegistrationChange, String> {
        let change =
            self.core_registry
                .capabilities
                .register(definition, availability, now_unix_ms)?;
        if change != core_registry::RegistrationChange::Unchanged {
            self.core_registry.refresh_updated_at();
            self.snapshot_revision = self.snapshot_revision.saturating_add(1);
        }
        Ok(change)
    }

    pub fn discover_capabilities(
        &self,
        proposal: &core_registry::IntentProposal,
        limit: usize,
    ) -> Result<Vec<core_registry::CapabilityMatch>, String> {
        self.core_registry.capabilities.discover(proposal, limit)
    }

    pub fn register_workspace(
        &mut self,
        workspace: core_registry::WorkspaceDefinition,
        now_unix_ms: u64,
    ) -> Result<(), String> {
        self.core_registry
            .workspaces
            .register_workspace(workspace, now_unix_ms)?;
        self.core_registry.refresh_updated_at();
        self.snapshot_revision = self.snapshot_revision.saturating_add(1);
        Ok(())
    }

    pub fn register_project(
        &mut self,
        project: core_registry::ProjectDefinition,
        now_unix_ms: u64,
    ) -> Result<(), String> {
        self.core_registry
            .workspaces
            .register_project(project.clone(), now_unix_ms)?;
        if !self
            .projects
            .iter()
            .any(|legacy| legacy.id == project.id.as_str())
        {
            self.projects.push(eevee_actions::ProjectRecord {
                id: project.id.to_string(),
                name: project.name,
                status: match project.status {
                    core_registry::ProjectStatus::Proposed => "proposed",
                    core_registry::ProjectStatus::Active => "active",
                    core_registry::ProjectStatus::Paused => "paused",
                    core_registry::ProjectStatus::Blocked => "blocked",
                    core_registry::ProjectStatus::Completed => "completed",
                    core_registry::ProjectStatus::Archived => "archived",
                }
                .into(),
                owner_agent: "core".into(),
                summary: project
                    .metadata
                    .get("summary")
                    .cloned()
                    .unwrap_or_else(|| "Registered project".into()),
                updated_at_unix_ms: u128::from(project.updated_at_unix_ms),
            });
        }
        self.core_registry.refresh_updated_at();
        self.snapshot_revision = self.snapshot_revision.saturating_add(1);
        Ok(())
    }

    pub fn register_goal_authorization(
        &mut self,
        envelope: core_registry::AuthorizationEnvelope,
    ) -> Result<(), String> {
        self.core_registry.register_authorization(envelope)?;
        self.snapshot_revision = self.snapshot_revision.saturating_add(1);
        Ok(())
    }

    pub fn record_execution_failure(
        &mut self,
        entry: core_registry::FailureEntry,
    ) -> Result<(), String> {
        self.core_registry.failures.record(entry)?;
        self.core_registry.refresh_updated_at();
        self.snapshot_revision = self.snapshot_revision.saturating_add(1);
        Ok(())
    }

    pub fn create_goal_with_authorization(
        &mut self,
        definition: eevee_actions::GoalDefinition,
        envelope: core_registry::AuthorizationEnvelope,
        now_unix_ms: u64,
    ) -> Result<eevee_actions::GoalId, String> {
        if self.domain_state.controls.shutdown_requested {
            return Err("Emergency shutdown is engaged; new goals are disabled".into());
        }
        definition.validate()?;
        envelope.validate()?;
        if envelope.goal_id != definition.id.as_str() {
            return Err("Authorization envelope must bind the exact goal id".into());
        }
        if now_unix_ms < envelope.created_at_unix_ms || now_unix_ms > envelope.expires_at_unix_ms {
            return Err("Authorization envelope must be active when the goal is created".into());
        }
        if self.goal_execution.goal(&definition.id).is_ok() {
            return Err(format!("Goal '{}' already exists", definition.id));
        }
        if self.core_registry.authorizations.contains_key(&envelope.id) {
            return Err(format!(
                "Authorization envelope '{}' already exists",
                envelope.id
            ));
        }
        for capability_id in &envelope.scope.capability_ids {
            let registration = self
                .core_registry
                .capabilities
                .get(capability_id)
                .ok_or_else(|| {
                    format!("Authorization references unknown capability '{capability_id}'")
                })?;
            if !registration.availability.can_discover() {
                return Err(format!(
                    "Authorization references unavailable capability '{capability_id}'"
                ));
            }
        }
        if let Some(project_id) = envelope.scope.project_id.as_ref() {
            let project = self
                .core_registry
                .workspaces
                .project(project_id)
                .ok_or_else(|| {
                    format!("Authorization references unknown project '{project_id}'")
                })?;
            if let Some(workspace_id) = envelope.scope.workspace_id.as_ref()
                && workspace_id != &project.workspace_id
            {
                return Err("Authorization project and workspace do not agree".into());
            }
        }

        let goal_id = definition.id.clone();
        self.goal_execution
            .create_goal(definition, now_unix_ms)
            .map_err(|error| error.to_string())?;
        self.core_registry.register_authorization(envelope)?;
        self.core_registry.refresh_updated_at();
        self.snapshot_revision = self.snapshot_revision.saturating_add(1);
        Ok(goal_id)
    }

    pub fn registered_goal(
        &self,
        goal_id: &eevee_actions::GoalId,
    ) -> Result<&eevee_actions::GoalExecutionState, String> {
        self.goal_execution
            .goal(goal_id)
            .map_err(|error| error.to_string())
    }

    pub fn application_state(&self) -> ApplicationStateSnapshot {
        self.application_state.snapshot()
    }

    pub fn transition_application_state(
        &mut self,
        event: EeveeStateEvent,
        reason: impl Into<String>,
    ) -> Result<ApplicationStateSnapshot, InvalidStateTransition> {
        self.application_state.transition(event, reason)
    }

    #[cfg(any(test, debug_assertions))]
    pub fn set_development_application_state(&mut self, state: EeveeApplicationState) {
        self.application_state.set_development_state(state);
    }

    /// Work she has handed off.
    pub fn deputies(&self) -> &deputy::Deputies {
        &self.deputies
    }

    pub fn deputies_mut(&mut self) -> &mut deputy::Deputies {
        &mut self.deputies
    }

    /// What has actually been said, newest last.
    ///
    /// Read by the initiative tick to find her own refusals — the sentences in
    /// which she said she could not do something, which are the most reliable
    /// pointer to a real defect this system produces.
    pub fn conversation_log(&self) -> &[ConversationEntry] {
        &self.conversation_log
    }

    pub fn initiative(&self) -> &initiative::InitiativeLog {
        &self.initiative
    }

    pub fn initiative_mut(&mut self) -> &mut initiative::InitiativeLog {
        &mut self.initiative
    }

    /// Everything he asked to be told later, soonest first.
    pub fn reminders(&self) -> Vec<&reminders::Reminder> {
        self.reminders.outstanding()
    }

    pub fn set_reminder(
        &mut self,
        text: &str,
        due_at_unix_ms: u64,
        now_unix_ms: u64,
    ) -> Result<reminders::Reminder, reminders::ReminderError> {
        let reminder = self.reminders.set(text, due_at_unix_ms, now_unix_ms)?;
        self.note_activity("Reminder set", bounded_context_text(&reminder.text, 200));
        Ok(reminder)
    }

    pub fn cancel_reminder(
        &mut self,
        id: &str,
    ) -> Result<reminders::Reminder, reminders::ReminderError> {
        let reminder = self.reminders.cancel(id)?;
        self.note_activity(
            "Reminder cancelled",
            bounded_context_text(&reminder.text, 200),
        );
        Ok(reminder)
    }

    /// The one reminder to say next, if any has come due.
    pub fn due_reminder(&self, now_unix_ms: u64) -> Option<&reminders::Reminder> {
        self.reminders.next_due(now_unix_ms)
    }

    /// Record that a reminder was actually said.
    ///
    /// Recorded as a durable domain event, not only in the read model: a
    /// reminder that fired and left no trace is indistinguishable from one that
    /// silently never arrived, which is the failure a reminder cannot have.
    pub fn mark_reminder_delivered(
        &mut self,
        id: &str,
        now_unix_ms: u64,
    ) -> Result<(), reminders::ReminderError> {
        self.reminders.mark_delivered(id, now_unix_ms)?;
        let text = self
            .reminders
            .all()
            .iter()
            .find(|reminder| reminder.id == id)
            .map(|reminder| reminder.text.clone())
            .unwrap_or_default();
        self.record(EventEnvelope::new(
            EventPayload::Domain(DomainEvent::ReminderDelivered {
                reminder_id: id.to_string(),
                text: bounded_context_text(&text, 200),
            }),
            "eevee-runtime",
            "eevee-reminders",
            CorrelationId::new(format!("reminder-{id}")),
        ));
        self.note_activity("Reminder delivered", bounded_context_text(&text, 200));
        Ok(())
    }

    pub fn set_owner_location(&mut self, location: impl Into<String>) -> Result<(), String> {
        let location = location.into().trim().to_string();
        if location.is_empty() || location.len() > 120 || location.contains(['\n', '\r']) {
            return Err("Owner location must be a city/region under 120 characters".to_string());
        }
        self.owner_location = Some(location);
        Ok(())
    }

    pub fn finish_current_session(&mut self) {
        let _ = self.transition_application_state(
            EeveeStateEvent::ShutdownRequested,
            "application shutdown requested",
        );
        self.session_manager
            .finalize_current_session(self.event_log.len() as u64);
        self.status = RuntimeStatus::Stopping;
        self.latest_event_summary = "Runtime session finalized".to_string();
    }

    pub fn connect_mission_control(&mut self) -> MissionControlSnapshot {
        self.record(EventEnvelope::new(
            EventPayload::Ephemeral(EphemeralEvent::MissionControlClientConnected),
            "desktop-ui",
            "mission-control",
            CorrelationId::new("mission-control-connect"),
        ));
        self.snapshot()
    }

    pub fn submit_local_command(&mut self, command: impl Into<String>) -> LocalCommandOutcome {
        self.submit_command_inner(command.into(), true)
    }

    /// Record one direct user/assistant exchange in Eevee's conversation log.
    pub fn record_conversation_exchange(
        &mut self,
        prompt: impl Into<String>,
        response: impl Into<String>,
        entry_type: ConversationEntryType,
    ) {
        self.record_owner_utterance(prompt);
        self.record_assistant_reply(response, entry_type);
    }

    /// Post what the owner just said, the moment he says it.
    ///
    /// Split out of `record_conversation_exchange` because that method could
    /// only write the pair, and the pair is only complete when Eevee has
    /// finished answering. A turn that spends a minute in tools therefore kept
    /// his own sentence off his screen for that whole minute — the owner,
    /// 2026-08-07: "when I text her, it takes forever to show up on the UI".
    /// His words are a fact as soon as he sends them; nothing about them is
    /// waiting on her.
    ///
    /// Pairs with [`Self::record_assistant_reply`]. Together they are exactly
    /// the old method, in the order the two halves actually happen.
    pub fn record_owner_utterance(&mut self, prompt: impl Into<String>) {
        let prompt = prompt.into();
        // One completed exchange is one turn of distance from whatever the
        // active topic was. Ageing here rather than in `conversation_request`
        // is deliberate: that method is a pure read and may be called more
        // than once for the same utterance, which would age the topic twice.
        self.age_active_topic();
        let correlation_id = CorrelationId::new(format!("conversation-{}", self.next_activity_id));
        self.note_conversation("USER", prompt.clone(), ConversationEntryType::User);
        self.record(EventEnvelope::new(
            EventPayload::Domain(DomainEvent::LocalCommandReceived { command: prompt }),
            "mission-control",
            "eevee-conversation",
            correlation_id,
        ));
    }

    /// Post Eevee's answer, with the owner's half already on the log.
    pub fn record_assistant_reply(
        &mut self,
        response: impl Into<String>,
        entry_type: ConversationEntryType,
    ) {
        let response = response.into();
        let correlation_id = CorrelationId::new(format!("conversation-{}", self.next_activity_id));
        self.note_conversation("Eevee", response.clone(), entry_type);
        self.note_activity("Eevee answered directly", response.clone());
        self.latest_event_summary = response;
        self.record(EventEnvelope::new(
            EventPayload::Projection(ProjectionEvent::MissionControlUpdated),
            "runtime",
            "eevee-runtime",
            correlation_id,
        ));
    }

    /// Post one thing Eevee said on her way to the answer.
    ///
    /// See [`ConversationEntryType::Narration`] for why these are kept at all
    /// and why they are kept apart from what she remembers. Deliberately quiet
    /// otherwise: no activity entry and no `latest_event_summary`, because a
    /// line she is about to follow with a tool call is not the headline of
    /// anything — it would push the last real answer out of every HUD readout
    /// that shows "the latest thing".
    pub fn record_narration(&mut self, message: impl Into<String>) {
        self.note_conversation("Eevee", message, ConversationEntryType::Narration);
        self.record(EventEnvelope::new(
            EventPayload::Projection(ProjectionEvent::MissionControlUpdated),
            "runtime",
            "eevee-runtime",
            CorrelationId::new(format!("narration-{}", self.next_activity_id)),
        ));
    }

    /// One line from Eevee with no owner turn attached — a deputy landing, a
    /// job check-in — posted to the transcript the moment it happens instead
    /// of waiting to ride along on his next message.
    ///
    /// `AgentResult` deliberately: it renders in the transcript (the display
    /// filter is a deny-list) and it maps to the assistant role in
    /// `conversation_history`, so she remembers having said it and does not
    /// say it a second time when he next speaks.
    pub fn record_assistant_notice(&mut self, message: impl Into<String>) {
        let message = message.into();
        let correlation_id = CorrelationId::new(format!("notice-{}", self.next_activity_id));
        self.note_conversation("Eevee", message.clone(), ConversationEntryType::AgentResult);
        self.note_activity("Eevee posted a live notice", message.clone());
        self.latest_event_summary = message;
        self.record(EventEnvelope::new(
            EventPayload::Projection(ProjectionEvent::MissionControlUpdated),
            "runtime",
            "eevee-runtime",
            correlation_id,
        ));
    }

    /// Runs a planner-suggested command without echoing it as a user message.
    pub fn submit_suggested_command(&mut self, command: impl Into<String>) -> LocalCommandOutcome {
        self.submit_command_inner(command.into(), false)
    }

    fn submit_command_inner(&mut self, command: String, note_user: bool) -> LocalCommandOutcome {
        let normalized = command.trim().to_ascii_lowercase();
        let correlation_id = CorrelationId::new(format!("local-command-{}", self.next_activity_id));

        if note_user {
            self.note_conversation("USER", command.trim(), ConversationEntryType::User);
        }

        self.record(EventEnvelope::new(
            EventPayload::Domain(DomainEvent::LocalCommandReceived {
                command: command.clone(),
            }),
            "mission-control",
            "eevee-runtime",
            correlation_id.clone(),
        ));

        if normalized.is_empty() {
            self.note_activity(
                "Command ignored",
                "Mission Control submitted an empty local command",
            );
            self.latest_event_summary = "Empty command ignored by Runtime".to_string();
        } else if normalized == "create test task" {
            self.create_test_task(correlation_id.clone());
        } else if normalized == "request approval" {
            self.create_approval_request(correlation_id.clone());
        } else if normalized == "show status" {
            self.note_activity(
                "Runtime status requested",
                format!(
                    "Runtime {}, Kernel {}, Event System {}",
                    self.status_label(),
                    self.kernel.status_label(),
                    self.event_system_status_label()
                ),
            );
            self.latest_event_summary = "Runtime status projected to Mission Control".to_string();
        } else {
            self.note_activity(
                "Planner requested",
                format!(
                    "Runtime routed freeform text to PlannerProvider: '{}'",
                    command
                ),
            );
            self.session_manager.count_planner_request();
            self.latest_event_summary = "Planner advisory request queued".to_string();

            self.record(EventEnvelope::new(
                EventPayload::Projection(ProjectionEvent::MissionControlUpdated),
                "runtime",
                "eevee-runtime",
                correlation_id,
            ));

            return LocalCommandOutcome::PlannerRequired(PlannerRequest { prompt: command });
        }

        self.record(EventEnvelope::new(
            EventPayload::Projection(ProjectionEvent::MissionControlUpdated),
            "runtime",
            "eevee-runtime",
            correlation_id.clone(),
        ));
        self.record(EventEnvelope::new(
            EventPayload::Ephemeral(EphemeralEvent::LocalCommandResponse {
                summary: self.latest_event_summary.clone(),
            }),
            "runtime",
            "eevee-runtime",
            correlation_id,
        ));

        LocalCommandOutcome::Snapshot
    }

    pub fn record_planner_response(
        &mut self,
        request: PlannerRequest,
        result: Result<PlannerResponse, String>,
    ) {
        let correlation_id =
            CorrelationId::new(format!("planner-response-{}", self.next_activity_id));

        match result {
            Ok(response) => {
                self.latest_event_summary = format!(
                    "Planner advisory response received from {}",
                    response.provider
                );
                self.note_activity(
                    "Planner response",
                    format!(
                        "{} answered freeform command '{}'",
                        response.provider, request.prompt
                    ),
                );
                self.note_planner_decision(response.decision);
                self.record(EventEnvelope::new(
                    EventPayload::Domain(DomainEvent::PlannerResponseReceived {
                        provider: response.provider,
                    }),
                    "runtime",
                    "eevee-runtime",
                    correlation_id.clone(),
                ));
                self.record(EventEnvelope::new(
                    EventPayload::Ephemeral(EphemeralEvent::PlannerResponseProjected {
                        summary: self.latest_event_summary.clone(),
                    }),
                    "runtime",
                    "eevee-runtime",
                    correlation_id.clone(),
                ));
            }
            Err(error) => {
                self.latest_event_summary = "Planner advisory response failed".to_string();
                self.note_activity("Planner error", error.clone());
                self.note_conversation(
                    "Eevee",
                    ConversationFallback::UnexpectedInternalError.message(),
                    ConversationEntryType::Blocked,
                );
            }
        }

        self.record(EventEnvelope::new(
            EventPayload::Projection(ProjectionEvent::MissionControlUpdated),
            "runtime",
            "eevee-runtime",
            correlation_id,
        ));
    }

    pub fn approve_pending_approval(&mut self, approval_id: impl AsRef<str>) -> Result<(), String> {
        self.resolve_pending_approval(approval_id.as_ref(), true)
    }

    pub fn approval_history(&self) -> &[PendingApproval] {
        self.kernel.approval_history()
    }

    /// Ask the owner, in his own words, for one consequential thing — and wait.
    ///
    /// # Why this exists
    ///
    /// Every dangerous action Hermes could take was answered by
    /// `set_approval_callback(lambda ...: "deny")` in the gateway bridge: a
    /// blanket refusal with no path through it. That is not the rule the owner
    /// gave. His rule was that she should have "no guardrails besides spending
    /// money or things that she should decide genuinely need my approval" —
    /// which is not a wall, it is a *question she is expected to ask*.
    ///
    /// A blanket deny has no question in it. She could not push a branch, and
    /// she could not ask to either; the refusal happened inside a Python lambda
    /// several processes away from anyone who could say yes. So the interesting
    /// half of his rule — that she uses judgment about what needs him — was
    /// unreachable, and what he actually experienced was an assistant that
    /// could not act.
    ///
    /// This is the missing channel. She classifies the action herself (see
    /// `_eevee_consequence` in the gateway bridge); when she judges that it
    /// genuinely needs him, it arrives here as a real pending approval on the
    /// same surface every other approval uses, and the calling thread blocks on
    /// his answer.
    ///
    /// # Why it reuses `request_capability` rather than a bound approval
    ///
    /// A bound approval is tied to an exact typed action with a digest, which
    /// is right for a planned tool invocation and impossible for "she is about
    /// to run `git push`" — there is no persisted plan to bind to. The scope
    /// and reason carry the whole description, and the timeout below is what
    /// bounds the risk instead of a binding.
    pub fn request_owner_consent(
        &mut self,
        capability: &str,
        scope: &str,
        reason: &str,
    ) -> Result<String, String> {
        let capability = capability.trim();
        let scope = scope.trim();
        let reason = reason.trim();
        if capability.is_empty() || scope.is_empty() || reason.is_empty() {
            return Err("A consent request needs a capability, a scope and a reason".into());
        }
        // Bounded because these strings are rendered on the approval surface
        // and originate with the model. Long enough for a real sentence about
        // what she is about to do, short enough that it cannot flood the view.
        if capability.chars().count() > 120
            || scope.chars().count() > 200
            || reason.chars().count() > 1_000
        {
            return Err("A consent request was longer than the approval surface accepts".into());
        }

        // Unique without a uuid dependency: the approval sequence never
        // repeats within a process, and the clock separates processes.
        let correlation_id = CorrelationId::new(format!(
            "conversation-consent-{}-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|elapsed| elapsed.as_millis())
                .unwrap_or_default(),
            self.kernel.approval_history().len(),
        ));
        let request = CapabilityRequest {
            actor: "eevee-conversation".to_string(),
            capability: capability.to_string(),
            scope: scope.to_string(),
            reason: reason.to_string(),
            binding: None,
        };
        let (approval, events) = self.kernel.request_capability(request, correlation_id);
        self.session_manager.count_approval_requested();
        for event in events {
            self.record(event);
        }
        self.note_activity(
            "Consent requested",
            format!("Eevee is waiting on an answer for {scope}"),
        );
        Ok(approval.id)
    }

    /// Where one consent request has got to.
    ///
    /// Deliberately its own three-state answer rather than the Kernel's
    /// `ApprovalStatus`: the caller is a socket handler that only needs to know
    /// whether to proceed, refuse, or keep waiting, and collapsing the
    /// distinction between denied, revoked, expired and forgotten here means
    /// the waiting loop cannot accidentally treat one of them as a yes.
    pub fn consent_outcome(&self, approval_id: &str) -> ConsentOutcome {
        let Some(approval) = self
            .kernel
            .approval_history()
            .iter()
            .find(|approval| approval.id == approval_id)
        else {
            return ConsentOutcome::Refused("the request expired before he answered");
        };
        match approval.status {
            ApprovalStatus::Pending => ConsentOutcome::Pending,
            ApprovalStatus::Approved | ApprovalStatus::Consumed => ConsentOutcome::Granted,
            ApprovalStatus::Denied => ConsentOutcome::Refused("he said no"),
            ApprovalStatus::Revoked => ConsentOutcome::Refused("he took the approval back"),
            ApprovalStatus::Expired => ConsentOutcome::Refused("the request timed out"),
        }
    }

    /// Age out any approval whose window closed while he was not looking.
    ///
    /// Nothing did this while the app ran: expiry happened only at restart
    /// recovery and at the moment something tried to authorize. So a proposal
    /// he ignored stayed `Pending` for the life of the process and held the
    /// approval surface against every one after it.
    pub fn expire_stale_approvals(&mut self, now_unix_ms: u64) -> Vec<String> {
        self.kernel.expire_stale_approvals(now_unix_ms)
    }

    /// Submit one already-canonicalized exact action to the Kernel. Compatibility
    /// adapters such as scheduling use this instead of creating a parallel
    /// approval record.
    pub fn request_bound_capability(
        &mut self,
        request: CapabilityRequest,
        correlation_id: CorrelationId,
    ) -> Result<String, String> {
        let binding = request
            .binding
            .as_ref()
            .ok_or_else(|| "Bound capability request omitted its exact action".to_string())?
            .clone();
        if let Some(existing) = self.kernel.approval_history().iter().find(|approval| {
            matches!(
                approval.status,
                ApprovalStatus::Pending | ApprovalStatus::Approved
            ) && approval.binding.as_ref().is_some_and(|candidate| {
                candidate.tool_invocation_id == binding.tool_invocation_id
                    && candidate.action_digest == binding.action_digest
                    && candidate.idempotency_key == binding.idempotency_key
                    && candidate.expires_at_unix_ms > binding.requested_at_unix_ms
            })
        }) {
            return Ok(existing.id.clone());
        }
        let (approval, events) = self
            .kernel
            .request_bound_capability(request, correlation_id.clone())?;
        self.session_manager.count_approval_requested();
        for event in events {
            self.record(event);
        }
        self.record(EventEnvelope::new(
            EventPayload::Audit(AuditEvent::BoundApprovalRecorded {
                approval_id: approval.id.clone(),
                goal_id: binding.goal_id,
                action_digest: binding.action_digest,
                expires_at_unix_ms: binding.expires_at_unix_ms,
            }),
            "eevee-kernel",
            "eevee-runtime",
            correlation_id,
        ));
        Ok(approval.id)
    }

    pub fn deny_pending_approval(&mut self, approval_id: impl AsRef<str>) -> Result<(), String> {
        self.resolve_pending_approval(approval_id.as_ref(), false)
    }

    /// File a capability request on behalf of one parked Hermes worker.
    /// The Kernel remains the sole creator and authority for the approval.
    pub fn request_agent_capability(
        &mut self,
        actor: impl Into<String>,
        capability: impl Into<String>,
        scope: impl Into<String>,
        reason: impl Into<String>,
        correlation_id: CorrelationId,
    ) -> String {
        let _ = self.transition_application_state(
            EeveeStateEvent::ApprovalRequested,
            "kernel capability approval requested",
        );
        let request = CapabilityRequest {
            actor: actor.into(),
            capability: capability.into(),
            scope: scope.into(),
            reason: reason.into(),
            binding: None,
        };
        let (approval, events) = self
            .kernel
            .request_capability(request, correlation_id.clone());
        self.session_manager.count_approval_requested();
        for event in events {
            self.record(event);
        }
        self.record(EventEnvelope::new(
            EventPayload::Projection(ProjectionEvent::MissionControlUpdated),
            "hermes",
            "eevee-runtime",
            correlation_id,
        ));
        approval.id
    }

    /// Resolve an agent approval without marking its task complete. The task
    /// remains parked until the waiting broker resumes and emits Running.
    pub fn resolve_agent_approval(
        &mut self,
        approval_id: &str,
        approved: bool,
    ) -> Result<(), String> {
        if self.application_state.snapshot().state != EeveeApplicationState::AwaitingApproval {
            self.transition_application_state(
                EeveeStateEvent::ApprovalRequested,
                "synchronized with a persisted pending approval",
            )
            .map_err(|error| error.to_string())?;
        }
        self.transition_application_state(
            EeveeStateEvent::ApprovalResolved,
            if approved {
                "owner approved the pending capability"
            } else {
                "owner denied the pending capability"
            },
        )
        .map_err(|error| error.to_string())?;
        let correlation_id = CorrelationId::new(format!("{approval_id}-agent-resolution"));
        let events = self
            .kernel
            .resolve_approval(approval_id, approved, correlation_id.clone())?;
        self.session_manager.count_approval_resolved();
        for event in events {
            self.record(event);
        }
        self.record(EventEnvelope::new(
            EventPayload::Projection(ProjectionEvent::MissionControlUpdated),
            "hermes",
            "eevee-runtime",
            correlation_id,
        ));
        Ok(())
    }

    pub fn clear_local_runtime_history(&mut self) {
        let correlation_id = CorrelationId::new("clear-local-runtime-history");

        for event in self
            .kernel
            .authorize_clear_runtime_history("mission-control", correlation_id.clone())
        {
            self.record(event);
        }

        self.active_tasks.clear();
        self.kernel.restore_approval_history(Vec::new());
        self.session_reports = default_session_reports();
        self.session_manager.reset_for_local_history_clear();
        self.recent_activity.clear();
        self.conversation_log = default_conversation_log();
        // A clear that spared the archive would leave the owner's history
        // intact behind a control that says it erased it.
        self.conversation_archive.clear();
        self.projects.clear();
        self.current_project_id = None;
        self.agent_reports.clear();
        self.next_task_id = 1;
        self.next_activity_id = 1;
        self.next_conversation_id = next_conversation_id(&self.conversation_log);
        self.latest_event_summary = "Local Runtime history cleared".to_string();
        self.note_activity(
            "Local Runtime history cleared",
            "Conversation, activity, tasks, approvals, and Session Reports were reset locally.",
        );

        self.record(EventEnvelope::new(
            EventPayload::Projection(ProjectionEvent::MissionControlUpdated),
            "runtime",
            "eevee-runtime",
            correlation_id,
        ));
    }

    /// Remove the task projection without erasing unrelated conversation or
    /// operational history. The Hermes engine cancels live workers first.
    pub fn clear_active_tasks(&mut self) -> usize {
        let removed = self.active_tasks.len();
        self.active_tasks.clear();
        self.latest_event_summary = format!("Cleared {removed} active task(s)");
        self.note_activity("Active tasks cleared", self.latest_event_summary.clone());
        removed
    }

    /// Remove only the requested live task projections after the Hermes
    /// engine has aborted their worker processes.
    pub fn remove_active_tasks(&mut self, task_ids: &[String]) -> usize {
        let before = self.active_tasks.len();
        self.active_tasks
            .retain(|task| !task_ids.iter().any(|id| id == &task.id));
        let removed = before - self.active_tasks.len();
        self.latest_event_summary = format!("Stopped {removed} agent task(s)");
        self.note_activity("Agent work stopped", self.latest_event_summary.clone());
        removed
    }

    pub fn dismiss_finished_tasks(&mut self) -> usize {
        let before = self.active_tasks.len();
        self.active_tasks
            .retain(|task| !matches!(task.status, TaskStatus::Completed | TaskStatus::Blocked));
        let removed = before - self.active_tasks.len();
        self.latest_event_summary = format!("Dismissed {removed} finished task(s)");
        self.note_activity(
            "Finished tasks dismissed",
            self.latest_event_summary.clone(),
        );
        removed
    }

    /// Reset the visible conversation without touching the archive.
    ///
    /// This is reached by "clear chat" and "start a new conversation" — a
    /// request for a clean screen, not for erasure. Deleting six months of
    /// history on those words would be a surprise the owner cannot undo;
    /// `clear_local_runtime_history` is the explicit, kernel-authorized erase
    /// and that one does take the archive with it.
    pub fn clear_conversation(&mut self) {
        self.conversation_log = default_conversation_log();
        self.next_conversation_id = next_conversation_id(&self.conversation_log);
        self.latest_event_summary = "Conversation cleared".to_string();
        self.note_activity(
            "Conversation cleared",
            "Eevee started a clean conversation view",
        );
    }

    pub fn request_privileged_demo_task(&mut self) {
        let task_id = format!("task-{}", self.next_task_id);
        self.next_task_id += 1;
        let correlation_id = CorrelationId::new(format!("{}-correlation", task_id));

        self.active_tasks.push(ActiveTask {
            id: task_id.clone(),
            title: "Demonstrate Kernel-gated capability request".to_string(),
            status: TaskStatus::WaitingForApproval,
            current_step: "Waiting for Kernel approval".to_string(),
        });
        self.session_manager.count_task_created();

        self.record(EventEnvelope::new(
            EventPayload::Domain(DomainEvent::TaskStarted {
                task_id,
                title: "Demonstrate Kernel-gated capability request".to_string(),
            }),
            "desktop-ui",
            "eevee-runtime",
            correlation_id.clone(),
        ));

        let request = CapabilityRequest {
            actor: "mission-control".to_string(),
            capability: "read_runtime_diagnostics".to_string(),
            scope: "local_runtime_state".to_string(),
            reason: "Mission Control needs an approved path for privileged diagnostics."
                .to_string(),
            binding: None,
        };
        let (_approval, events) = self
            .kernel
            .request_capability(request, correlation_id.clone());
        self.session_manager.count_approval_requested();

        for event in events {
            self.record(event);
        }

        self.record(EventEnvelope::new(
            EventPayload::Projection(ProjectionEvent::ActiveWorkChanged),
            "runtime",
            "eevee-runtime",
            correlation_id.clone(),
        ));
        self.record(EventEnvelope::new(
            EventPayload::Ephemeral(EphemeralEvent::RuntimeHeartbeat {
                status: self.status_label().to_string(),
            }),
            "runtime",
            "eevee-runtime",
            correlation_id,
        ));
    }

    pub fn emit_test_runtime_event(&mut self) {
        let task_id = format!("task-{}", self.next_task_id);
        self.next_task_id += 1;
        let correlation_id = CorrelationId::new(format!("{}-test-event", task_id));
        let title = "Emit test runtime event".to_string();

        self.active_tasks.push(ActiveTask {
            id: task_id.clone(),
            title: title.clone(),
            status: TaskStatus::Running,
            current_step: "Routing test event through Runtime, Kernel, and Event System"
                .to_string(),
        });
        self.session_manager.count_task_created();

        self.record(EventEnvelope::new(
            EventPayload::Domain(DomainEvent::TaskStarted {
                task_id: task_id.clone(),
                title,
            }),
            "mission-control",
            "eevee-runtime",
            correlation_id.clone(),
        ));
        self.record(EventEnvelope::new(
            EventPayload::Domain(DomainEvent::RuntimeTestEventRequested {
                task_id: task_id.clone(),
            }),
            "mission-control",
            "eevee-runtime",
            correlation_id.clone(),
        ));

        for event in self.kernel.authorize_runtime_test_event(
            task_id.clone(),
            "mission-control",
            correlation_id.clone(),
        ) {
            self.record(event);
        }

        if let Some(task) = self
            .active_tasks
            .iter_mut()
            .find(|active_task| active_task.id == task_id)
        {
            task.status = TaskStatus::Completed;
            task.current_step =
                "Runtime event recorded and projected to Mission Control".to_string();
            self.session_manager.count_task_completed();
        }

        self.latest_event_summary = format!("Test runtime event completed for {}", task_id);
        self.note_activity(
            "Test runtime event",
            format!("Runtime, Kernel, and Event System completed {}", task_id),
        );

        self.record(EventEnvelope::new(
            EventPayload::Domain(DomainEvent::TaskCompleted {
                task_id: task_id.clone(),
            }),
            "runtime",
            "eevee-runtime",
            correlation_id.clone(),
        ));
        self.record(EventEnvelope::new(
            EventPayload::Projection(ProjectionEvent::ActiveWorkChanged),
            "runtime",
            "eevee-runtime",
            correlation_id.clone(),
        ));
        self.record(EventEnvelope::new(
            EventPayload::Projection(ProjectionEvent::MissionControlUpdated),
            "runtime",
            "eevee-runtime",
            correlation_id.clone(),
        ));
        self.record(EventEnvelope::new(
            EventPayload::Ephemeral(EphemeralEvent::RuntimeTestEventNotification {
                summary: self.latest_event_summary.clone(),
            }),
            "runtime",
            "eevee-runtime",
            correlation_id,
        ));
    }

    /// Recalls the smallest useful memory set for planning one objective.
    ///
    /// Goal planning runs on an external provider, so this goes through the
    /// provider recall gate: nothing is exposed unless the owner enabled
    /// provider recall, allowlisted the planner, and marked the individual
    /// memory for provider exposure. See [`recall_for_goal_planning`].
    pub fn recall_for_goal_planning(&mut self, objective: &str) -> Vec<PlannerMemory> {
        planner_memory::recall_for_goal_planning(&mut self.memory, objective, now_unix_ms())
    }

    /// Records a host-owned subsystem fact the runtime cannot observe itself,
    /// such as whether a voice credential is present or the local gateway is
    /// reachable.
    ///
    /// Only the allowlisted subsystems in [`REPORTABLE_SUBSYSTEMS`] may be
    /// reported. Everything else in System Status is derived from runtime
    /// state, so a caller cannot declare a subsystem healthy that the
    /// architecture never granted.
    pub fn report_subsystem_health(
        &mut self,
        report: SubsystemHealthReport,
    ) -> Result<MissionControlSnapshot, String> {
        self.reported_subsystem_health.record(report)?;
        self.snapshot_revision = self.snapshot_revision.saturating_add(1);
        self.record(EventEnvelope::new(
            EventPayload::Projection(ProjectionEvent::MissionControlUpdated),
            "runtime",
            "eevee-system-status",
            CorrelationId::new("eevee-system-status"),
        ));
        Ok(self.snapshot())
    }

    pub fn snapshot(&self) -> MissionControlSnapshot {
        let supervision = self.supervision.snapshot();
        let memory = self.memory.summary(&supervision);
        let agent_identities = self.memory.identities();
        let now = now_unix_ms();
        let recommendations = self
            .recommendations
            .ranked_available_at(now, MAX_RECOMMENDATIONS)
            .iter()
            .enumerate()
            .map(|(index, recommendation)| {
                recommendation_ui_summary(
                    recommendation,
                    index.saturating_add(1),
                    &self.goal_execution,
                    self.kernel.approval_history(),
                    &self.tool_registry,
                )
            })
            .collect();
        let recommendation_evaluation = self.recommendations.evaluations().last().map_or(
            RecommendationEvaluationUiSummary {
                status: RecommendationEvaluationOutcome::NoMeaningfulRecommendation,
                evaluated_at_unix_ms: None,
            },
            |evaluation| RecommendationEvaluationUiSummary {
                status: evaluation.outcome,
                evaluated_at_unix_ms: Some(evaluation.evaluated_at_unix_ms),
            },
        );
        let activity_reports = self
            .memory
            .activity_reports(&supervision)
            .into_iter()
            .take(5)
            .collect();
        let scheduling = scheduling_ui_summary(&self.scheduling);
        let tools = self.tool_registry.ui_projections();
        let system_status = system_status::build_system_status(system_status::SystemStatusInputs {
            runtime_status: self.status_label(),
            kernel_status: self.kernel.status_label(),
            event_system_status: self.event_system_status_label(),
            scheduler_degraded: scheduling.supervisor.degraded,
            // A tool executed by the Hermes child is not a broken tool. See
            // `ExecutorBackedTool::executed_by_hermes_child` — counting it here
            // is what kept the registry permanently DEGRADED on his screen.
            unavailable_tool_count: tools
                .iter()
                .filter(|tool| {
                    !tool.available && !ExecutorBackedTool::executed_by_hermes_child(&tool.tool_id)
                })
                .count(),
            total_tool_count: tools.len(),
            reported: &self.reported_subsystem_health,
        });
        MissionControlSnapshot {
            snapshot_revision: self.snapshot_revision,
            application_state: self.application_state.snapshot(),
            runtime_status: self.status_label().to_string(),
            kernel_status: self.kernel.status_label().to_string(),
            event_system_status: self.event_system_status_label().to_string(),
            event_count: self.event_log.len(),
            latest_event_summary: self.latest_event_summary.clone(),
            active_tasks: self.active_tasks.clone(),
            // `pending_approvals` now filters for itself, so this no longer
            // repeats the predicate.
            pending_approvals: self
                .kernel
                .pending_approvals()
                .into_iter()
                .cloned()
                .collect(),
            session_reports: self.session_reports.clone(),
            recent_activity: self.recent_activity.clone(),
            conversation_log: self.conversation_log.clone(),
            projects: self.projects.clone(),
            agent_reports: self.agent_reports.clone(),
            supervision,
            memory,
            memory_records: self.owner_memory_records(),
            memory_settings: self.owner_memory_settings().clone(),
            agent_identities,
            activity_reports,
            goals: self
                .goal_execution
                .goals()
                .map(|goal| {
                    let priority = self
                        .domain_state
                        .controls
                        .priorities
                        .get(goal.id.as_str())
                        .copied()
                        .unwrap_or(domains::TaskPriority::Normal);
                    goal_ui_summary_with_priority(goal, self.snapshot_revision, priority)
                })
                .collect(),
            recommendations,
            recommendation_evaluation,
            recommendation_proactivity: self.recommendations.proactivity(),
            analytics: self.analytics_ui_summary(),
            scheduling,
            agent_executions: self.bounded_agent_execution_projections(),
            tool_activity: bounded_tool_activity(self.goal_execution.goals()),
            narration: narration::bounded_narration(self.goal_execution.goals()),
            system_status,
            tools,
            authorizations: self
                .core_registry
                .authorizations
                .values()
                .map(|authorization| AuthorizationUiSummary {
                    authorization_id: authorization.id.to_string(),
                    goal_id: authorization.goal_id.clone(),
                    tool_ids: authorization.scope.tool_ids.iter().cloned().collect(),
                    project_id: authorization
                        .scope
                        .project_id
                        .as_ref()
                        .map(ToString::to_string),
                    revoked: authorization.revoked,
                })
                .collect(),
            all_work_paused: self.domain_state.controls.paused_targets.contains("all"),
            emergency_shutdown_requested: self.domain_state.controls.shutdown_requested,
            owner_settings: self.memory.owner_navigation_settings().clone(),
        }
    }

    pub fn events_by_class(&self, class: EventClass) -> Vec<&EventEnvelope> {
        self.event_log
            .iter()
            .filter(|event| event.class() == class)
            .collect()
    }

    pub fn event_count(&self) -> usize {
        self.event_log.len()
    }

    pub fn kernel_status(&self) -> &KernelStatus {
        self.kernel.status()
    }

    fn bounded_agent_execution_projections(&self) -> Vec<AgentExecutionUiProjection> {
        let mut projections = self.agent_execution.projections();
        projections.sort_by(|left, right| {
            left.status
                .is_terminal()
                .cmp(&right.status.is_terminal())
                .then_with(|| right.updated_at_unix_ms.cmp(&left.updated_at_unix_ms))
                .then_with(|| left.execution_id.cmp(&right.execution_id))
        });
        projections.truncate(MAX_AGENT_EXECUTION_UI_PROJECTIONS);
        projections
    }

    fn recover_agent_executions_after_restart(&mut self, now_unix_ms: u64) -> Result<(), String> {
        let decisions = self
            .agent_execution
            .service_mut()
            .recover_after_restart(now_unix_ms)
            .map_err(|error| error.to_string())?;
        for decision in decisions {
            let record = self
                .agent_execution
                .service()
                .execution(&decision.execution_id)
                .map_err(|error| error.to_string())?
                .clone();
            let correlation_id = CorrelationId::new(format!(
                "agent-execution-{}-restart-recovery",
                decision.execution_id
            ));
            self.record(EventEnvelope::new(
                EventPayload::Domain(DomainEvent::AgentExecutionRecoveryDecided {
                    execution_id: decision.execution_id.to_string(),
                    disposition: enum_label(&decision.disposition),
                    status: enum_label(&decision.status),
                }),
                "eevee-runtime",
                "eevee-agent-execution",
                correlation_id,
            ));
            self.record_agent_execution_transition(&record, "restart_recovery", now_unix_ms)
                .map_err(|error| error.to_string())?;
        }
        Ok(())
    }

    fn record_agent_execution_transition(
        &mut self,
        record: &eevee_actions::AgentExecutionRecord,
        event_code: &str,
        now_unix_ms: u64,
    ) -> Result<(), AgentExecutionError> {
        let metadata = agent_execution_audit_metadata(record, event_code, now_unix_ms)
            .map_err(AgentExecutionError::InvalidContract)?;
        let status = enum_label(&metadata.status);
        let correlation_id = CorrelationId::new(format!(
            "agent-execution-{}-{}",
            metadata.execution_id, metadata.event_code
        ));
        self.record(EventEnvelope::new(
            EventPayload::Domain(DomainEvent::AgentExecutionStatusChanged {
                execution_id: metadata.execution_id.clone(),
                goal_id: metadata.goal_id.clone(),
                step_id: metadata.step_id.clone(),
                worker_id: metadata.worker_id.clone(),
                status: status.clone(),
            }),
            "eevee-runtime",
            "eevee-agent-execution",
            correlation_id.clone(),
        ));
        self.record(EventEnvelope::new(
            EventPayload::Audit(AuditEvent::AgentExecutionMetadataRecorded {
                execution_id: metadata.execution_id.clone(),
                task_id: metadata.task_id,
                goal_id: metadata.goal_id,
                step_id: metadata.step_id,
                worker_id: metadata.worker_id,
                worker_version: metadata.worker_version,
                status: status.clone(),
                attempt_count: metadata.attempt_count,
                verified_evidence_count: metadata.verified_evidence_count,
                failure_code: metadata.failure_code,
                blocker_code: metadata.blocker_code,
                event_code: metadata.event_code,
            }),
            "eevee-runtime",
            "eevee-agent-execution",
            correlation_id.clone(),
        ));
        self.record(EventEnvelope::new(
            EventPayload::Projection(ProjectionEvent::AgentExecutionsChanged),
            "eevee-runtime",
            "eevee-agent-execution",
            correlation_id,
        ));

        // File the report, if this transition finished the job.
        //
        // `agent_reports` has held zero rows for the life of the database. Not
        // because delegation never ran, but because the execution machinery and
        // the reporting machinery were never introduced: `AgentReport` exists,
        // `AgentEvent::ReportRecorded` exists, the reducer handles it, the table
        // holds it and the UI renders it — and the only code that ever emitted
        // one was a test.
        //
        // Hooked here rather than at any one call site because fourteen
        // different paths reach a terminal state through this function, and
        // reporting from only the one somebody was looking at is how the
        // original gap happened.
        if let Some(report) = eevee_actions::reporting::report_from_execution(record) {
            // Through `apply_agent_event` rather than pushing onto
            // `agent_reports` directly. The reducer arm already handles
            // dedupe-by-id, the activity note and the event log; going around it
            // would put the report in the read model but leave no trace in the
            // trail, which is half of the bug being fixed here.
            let worker_id = record.task.worker_id.to_string();
            let task_id = record.task.id.to_string();
            let objective = record.task.objective.clone();
            self.apply_agent_event(
                &worker_id,
                &worker_id,
                &task_id,
                &objective,
                &eevee_actions::AgentEvent::ReportRecorded { report },
                CorrelationId::new(format!("agent-report-{}", record.id)),
            );
        }
        self.latest_event_summary =
            format!("Agent execution {} is {status}", metadata.execution_id);
        Ok(())
    }

    /// What happened to her background work while she was not running.
    ///
    /// # The failure this replaces
    ///
    /// Every job still marked Running was condemned, unconditionally, on every
    /// start. It could not do anything else: no pid was stored, so "did that
    /// process die with the app?" had no evidence behind it and the answer was
    /// always yes. Her own journal carries it as a known-wrong behaviour.
    ///
    /// It was wrong twice over. A deputy is spawned into its own process group,
    /// so a genuinely working agent could be declared dead and its answer
    /// discarded. And the failures it invented fed the initiative loop, which
    /// reads "a job failed" as something to go and investigate — an unattended
    /// model spending his money on a machine that was fine.
    ///
    /// # What it does instead
    ///
    /// Asks the machine. A process that is gone is `Failed`; one still running
    /// is left alone and picked back up. Then it asks whether this start
    /// followed an install, and if it did, hands his interrupted work to fresh
    /// deputies without waiting to be asked — his instruction, in his words:
    ///
    /// > "Everytime I rebuild and reinstall, Eevee should be able to
    /// > distinguish and tell 'I got an update, which means the workers I
    /// > dispatched died, let me re-task them again without Connor's manual
    /// > prompt'."
    ///
    /// The records are created here and the child processes are not: starting a
    /// process belongs to the desktop app, which reads
    /// [`Self::restart_facts`] on boot and spawns one per retasked job. The
    /// decision and its lineage are written down first so the trail exists even
    /// if the spawn never happens.
    fn settle_background_work_after_restart(
        &mut self,
        last_build: Option<relaunch::BuildIdentity>,
        now_unix_ms: u64,
        protected_deputy_ids: &HashSet<String>,
        retryable_deputy_ids: Option<&HashSet<String>>,
    ) {
        // Both sides have to be known. An unreadable executable, or a database
        // written before builds were recorded, means she cannot tell — and
        // "cannot tell" must read as "no update", or every first launch after
        // this ships would announce one.
        let after_update = match (last_build.as_ref(), self.current_build.as_ref()) {
            (Some(previous), Some(current)) => current.is_update_over(previous),
            _ => false,
        };

        let lost =
            self.deputies
                .resolve_orphans_with(now_unix_ms, after_update, &mut |job, now| {
                    protected_deputy_ids.contains(&job.id) || deputy::worker_is_alive(job, now)
                });
        for job in &lost {
            self.note_activity(
                if after_update {
                    "Job killed by the update"
                } else {
                    "Job did not survive the restart"
                },
                bounded_context_text(&job.objective, 200),
            );
        }

        let retryable = match retryable_deputy_ids {
            Some(verified) => lost
                .iter()
                .filter(|job| verified.contains(&job.id))
                .cloned()
                .collect::<Vec<_>>(),
            // Callers without the desktop's process-group preflight retain the
            // historical update-only policy. They never replay same-build
            // crashes on an unverified PID.
            None if after_update => lost.clone(),
            None => Vec::new(),
        };
        let (retasked, given_up) = if after_update {
            self.deputies
                .redispatch_killed_by_update(&retryable, now_unix_ms)
        } else {
            self.deputies
                .redispatch_after_verified_restart(&retryable, now_unix_ms)
        };
        // The lineage, in the trail. Work that starts itself and cannot be
        // audited is worse than work that does not start itself.
        for retry in &retasked {
            self.note_activity(
                format!(
                    "Continued after the {}: {} replaces {} (attempt {} of {})",
                    if after_update { "update" } else { "restart" },
                    retry.new_id,
                    retry.previous_id,
                    retry.attempt,
                    deputy::MAX_UPDATE_REDISPATCHES
                ),
                bounded_context_text(&retry.objective, 200),
            );
        }
        for abandoned in &given_up {
            self.note_activity(
                format!(
                    "Not re-tasked after the {}: {}",
                    if after_update { "update" } else { "restart" },
                    abandoned.why
                ),
                bounded_context_text(&abandoned.objective, 200),
            );
        }

        self.restart_facts = relaunch::RestartFacts {
            restarted_after_update: after_update,
            previous_build: last_build,
            current_build: self.current_build.clone(),
            jobs_lost: lost.iter().map(relaunch::LostJob::from).collect(),
            // A PID is not result reattachment: stdout still belongs to the
            // old desktop process. The desktop either replays a final envelope
            // or terminates/settles the old worker before constructing this
            // runtime. No surviving process is ever claimed as readopted.
            jobs_readopted: 0,
            jobs_retasked: retasked,
            jobs_given_up: given_up,
            noticed_at_unix_ms: now_unix_ms,
        };
    }

    /// What the last start-up found. See [`relaunch::RestartFacts`].
    pub fn restart_facts(&self) -> &relaunch::RestartFacts {
        &self.restart_facts
    }

    #[cfg(test)]
    fn restore_persisted_state(&mut self, restored: PersistedRuntimeState) {
        self.restore_persisted_state_with_protected_deputies(restored, &HashSet::new(), None);
    }

    fn restore_persisted_state_with_protected_deputies(
        &mut self,
        restored: PersistedRuntimeState,
        protected_deputy_ids: &HashSet<String>,
        retryable_deputy_ids: Option<&HashSet<String>>,
    ) {
        self.snapshot_revision = restored.snapshot_revision;
        if let Some(state) = restored.application_state {
            self.application_state.restore(state);
        }
        let restored_conversations = restored.conversation_log.len();
        let restored_activities = restored.recent_activity.len();
        let restored_tasks = restored.task_history.len();
        let restored_approvals = restored.approval_history.len();
        let restored_reports = restored.session_reports.len();

        self.owner_location = restored.owner_location;
        self.reminders = restored.reminders;
        self.deputies = restored.deputies;
        // Restored beside the deputies, and for the same reason twice over.
        //
        // It was persisted and loaded and then dropped on the floor here, which
        // meant the rate limits in `initiative` — one self-started job at a
        // time, forty-five minutes apart, twelve a day — read an empty log on
        // every restart and permitted a fresh job immediately. The launchd
        // scheduler saves the runtime roughly every minute, so the record was
        // also being wiped from disk continuously.
        //
        // Those limits are the entire safety case for letting her start work
        // unasked. A counter that resets bounds nothing.
        self.initiative = restored.initiative;
        self.current_project_id = restored.current_project_id;
        self.core_registry = restored.core_registry;
        self.domain_state = restored.domain_state;
        self.goal_execution = restored.goal_execution;
        self.recommendations = restored.recommendations;
        self.analytics = restored.analytics;
        self.scheduling = restored.scheduling;
        self.agent_execution = restored.agent_execution;
        self.supervision = restored.supervision;
        self.memory = restored.memory;
        self.supervision.restore_after_restart(now_unix_ms());
        self.session_manager = SessionManager::new(restored.sessions);
        self.active_tasks = restored.task_history;
        for task in &mut self.active_tasks {
            if matches!(
                task.status,
                TaskStatus::Running | TaskStatus::WaitingForApproval
            ) {
                task.status = TaskStatus::Blocked;
                task.current_step = "Interrupted when Eevee restarted; safe to retry".into();
            }
        }
        self.kernel
            .restore_approval_history(restored.approval_history);
        self.session_reports = if restored.session_reports.is_empty() {
            default_session_reports()
        } else {
            restored.session_reports
        };
        self.recent_activity = restored.recent_activity;
        self.projects = restored.projects;
        if let Err(error) = core_registry::import_legacy_projects(
            &mut self.core_registry,
            &self.projects,
            self.current_project_id.as_deref(),
            now_unix_ms(),
        ) {
            self.status = RuntimeStatus::Degraded(error.clone());
            self.latest_event_summary = error;
        }
        self.agent_reports = restored.agent_reports;
        self.conversation_log = if restored.conversation_log.is_empty() {
            default_conversation_log()
        } else {
            restored.conversation_log
        };
        self.latest_event_summary = restored
            .latest_event_summary
            .unwrap_or_else(|| "Previous Runtime state restored".to_string());
        if let Err(error) = self.recover_registered_goals_after_restart() {
            self.status = RuntimeStatus::Degraded(error.clone());
            self.latest_event_summary = error;
        } else if let Err(error) = self.recover_recommendations_after_restart() {
            self.status = RuntimeStatus::Degraded(error.clone());
            self.latest_event_summary = error;
        } else if let Err(error) = self.recover_scheduling_after_restart(now_unix_ms()) {
            self.status = RuntimeStatus::Degraded(error.clone());
            self.latest_event_summary = error;
        } else if let Err(error) = self.agent_execution.validate() {
            let error = format!("Invalid persisted agent execution state: {error}");
            self.status = RuntimeStatus::Degraded(error.clone());
            self.latest_event_summary = error;
        } else if let Err(error) = self.recover_agent_executions_after_restart(now_unix_ms()) {
            self.status = RuntimeStatus::Degraded(error.clone());
            self.latest_event_summary = error;
        }

        self.next_task_id = next_number_after_prefix(
            self.active_tasks.iter().map(|task| task.id.as_str()),
            "task-",
        );
        self.next_activity_id = next_number_after_prefix(
            self.recent_activity
                .iter()
                .map(|activity| activity.id.as_str()),
            "activity-",
        );
        self.next_conversation_id = next_conversation_id(&self.conversation_log);

        // Deliberately after the restore, not in the middle of it.
        //
        // The orphan pass used to run beside `self.initiative`, and every note
        // it wrote to the trail was overwritten two dozen lines later by
        // `self.recent_activity = restored.recent_activity`. The only record of
        // a job that died with the app was silently dropped on every start —
        // a thin version of the exact failure the pass exists to prevent. It
        // runs here, with the activity counter already settled, so what it
        // writes survives.
        self.settle_background_work_after_restart(
            restored.last_build,
            restore_clock_unix_ms(),
            protected_deputy_ids,
            retryable_deputy_ids,
        );

        let next_report_number = next_number_after_prefix(
            self.session_reports.iter().map(|report| report.id.as_str()),
            "session-report-",
        );
        let report = SessionReportSummary {
            id: format!("session-report-{}", next_report_number),
            title: self.session_manager.current_session.session_id.clone(),
            status: self.session_manager.current_report.runtime_health.clone(),
        };
        self.session_reports.insert(0, report);
        self.session_reports.truncate(8);
        self.note_activity(
            "Previous session restored",
            "Runtime loaded local history before Mission Control connected.",
        );
        self.note_activity(
            "Restoration detail",
            format!(
                "Restored {} conversation entries, {} activities, {} tasks, {} approvals, and {} prior reports.",
                restored_conversations,
                restored_activities,
                restored_tasks,
                restored_approvals,
                restored_reports
            ),
        );
    }

    /// Record the sanitized start of an external worker-runtime invocation.
    /// Objectives, command lines, provider details, paths, and process output
    /// deliberately do not cross this durable audit boundary.
    pub fn record_agent_runtime_execution_started(
        &mut self,
        task_id: impl Into<String>,
        agent_id: impl Into<String>,
        correlation_id: CorrelationId,
    ) {
        let task_id = task_id.into();
        let agent_id = agent_id.into();
        let source = format!("agent:{agent_id}");
        self.record(EventEnvelope::new(
            EventPayload::Audit(AuditEvent::AgentRuntimeExecutionStarted {
                task_id: task_id.clone(),
                agent_id: agent_id.clone(),
            }),
            "runtime",
            source,
            correlation_id.clone(),
        ));

        let Some(projection) = runtime_task_projection(&agent_id) else {
            return;
        };
        let Some(task_id) = sanitized_runtime_projection_task_id(&task_id) else {
            return;
        };

        if matches!(
            self.application_state.snapshot().state,
            EeveeApplicationState::Idle | EeveeApplicationState::Thinking
        ) {
            let _ = self.transition_application_state(
                EeveeStateEvent::DispatchStarted,
                projection.running_step,
            );
        }
        if matches!(
            self.application_state.snapshot().state,
            EeveeApplicationState::Dispatching
                | EeveeApplicationState::Thinking
                | EeveeApplicationState::Monitoring
        ) {
            let _ = self.transition_application_state(
                EeveeStateEvent::WorkerStarted,
                projection.running_step,
            );
        }

        if let Some(task) = self.active_tasks.iter_mut().find(|task| task.id == task_id) {
            task.title = projection.title.to_string();
            task.status = TaskStatus::Running;
            task.current_step = projection.running_step.to_string();
        } else {
            self.active_tasks.push(ActiveTask {
                id: task_id,
                title: projection.title.to_string(),
                status: TaskStatus::Running,
                current_step: projection.running_step.to_string(),
            });
            self.session_manager.count_task_created();
        }
        self.latest_event_summary = projection.running_step.to_string();
        self.record(EventEnvelope::new(
            EventPayload::Projection(ProjectionEvent::ActiveWorkChanged),
            "runtime",
            "eevee-runtime",
            correlation_id,
        ));
    }

    /// Record the sanitized terminal outcome of an external worker-runtime
    /// invocation. Raw stdout, stderr, errors, and invocation details remain
    /// outside the durable audit event.
    pub fn record_agent_runtime_execution_finished(
        &mut self,
        task_id: impl Into<String>,
        agent_id: impl Into<String>,
        status: eevee_actions::AgentTaskStatus,
        exit_code: Option<i32>,
        correlation_id: CorrelationId,
    ) {
        let task_id = task_id.into();
        let agent_id = agent_id.into();
        let source = format!("agent:{agent_id}");
        self.record(EventEnvelope::new(
            EventPayload::Audit(AuditEvent::AgentRuntimeExecutionFinished {
                task_id: task_id.clone(),
                agent_id: agent_id.clone(),
                status: enum_label(&status),
                exit_code,
            }),
            "runtime",
            source,
            correlation_id.clone(),
        ));

        let Some(projection) = runtime_task_projection(&agent_id) else {
            return;
        };
        let Some(task_id) = sanitized_runtime_projection_task_id(&task_id) else {
            return;
        };

        let projected_status = if status.is_success() {
            TaskStatus::Completed
        } else {
            TaskStatus::Blocked
        };
        let terminal_step = projection.terminal_step(status);
        let mut newly_terminal = true;
        if let Some(task) = self.active_tasks.iter_mut().find(|task| task.id == task_id) {
            newly_terminal = matches!(
                task.status,
                TaskStatus::Running | TaskStatus::WaitingForApproval
            );
            task.title = projection.title.to_string();
            task.status = projected_status;
            task.current_step = terminal_step.clone();
        } else {
            self.active_tasks.push(ActiveTask {
                id: task_id,
                title: projection.title.to_string(),
                status: projected_status,
                current_step: terminal_step.clone(),
            });
            self.session_manager.count_task_created();
        }
        if newly_terminal && status.is_success() {
            self.session_manager.count_task_completed();
        }

        self.latest_event_summary = terminal_step;
        let has_live_work = self.active_tasks.iter().any(|task| {
            matches!(
                task.status,
                TaskStatus::Running | TaskStatus::WaitingForApproval
            )
        });
        let all_terminal_work_succeeded = !has_live_work
            && self
                .active_tasks
                .iter()
                .all(|task| matches!(task.status, TaskStatus::Completed));
        if matches!(
            self.application_state.snapshot().state,
            EeveeApplicationState::Dispatching
                | EeveeApplicationState::Monitoring
                | EeveeApplicationState::Thinking
        ) {
            if all_terminal_work_succeeded {
                let _ = self.transition_application_state(
                    EeveeStateEvent::WorkVerified,
                    "all external worker runtime executions completed successfully",
                );
            } else if !has_live_work {
                let _ = self.transition_application_state(
                    EeveeStateEvent::FailureRaised,
                    "one or more external worker runtime executions did not complete successfully",
                );
            }
        }
        self.record(EventEnvelope::new(
            EventPayload::Projection(ProjectionEvent::ActiveWorkChanged),
            "runtime",
            "eevee-runtime",
            correlation_id,
        ));
    }

    /// Project one Hermes agent event into the runtime read model + event log.
    /// Called by the engine (the sole runtime owner) as agent events arrive.
    pub fn apply_agent_event(
        &mut self,
        agent_id: &str,
        agent_display_name: &str,
        task_id: &str,
        objective: &str,
        event: &eevee_actions::AgentEvent,
        correlation_id: CorrelationId,
    ) {
        use eevee_actions::{AgentEvent as AE, AgentState};

        let source = format!("agent:{agent_id}");
        let record_domain = |payload: DomainEvent, this: &mut Self| {
            this.record(EventEnvelope::new(
                EventPayload::Domain(payload),
                "hermes",
                source.clone(),
                correlation_id.clone(),
            ));
        };

        match event {
            AE::Heartbeat { .. } => {
                if self
                    .supervision
                    .heartbeat(task_id, now_unix_ms())
                    .unwrap_or(false)
                {
                    self.project_supervision_recovery("worker heartbeat resumed");
                }
            }
            AE::Progress {
                percent,
                current_step,
            } => {
                if self
                    .supervision
                    .progress(task_id, *percent, current_step.clone(), now_unix_ms())
                    .unwrap_or(false)
                {
                    self.project_supervision_recovery("worker progress resumed");
                }
            }
            AE::StateChanged { state } => {
                if *state == AgentState::Starting
                    && matches!(
                        self.application_state.snapshot().state,
                        EeveeApplicationState::Warning | EeveeApplicationState::Error
                    )
                {
                    let _ = self.transition_application_state(
                        EeveeStateEvent::Recovered,
                        format!("retrying agent {agent_id}"),
                    );
                }
                let transition = match state {
                    AgentState::Starting => Some(EeveeStateEvent::DispatchStarted),
                    AgentState::Running | AgentState::WaitingForTool => {
                        Some(EeveeStateEvent::WorkerStarted)
                    }
                    AgentState::WaitingForApproval => Some(EeveeStateEvent::ApprovalRequested),
                    AgentState::Completed => None,
                    AgentState::Failed | AgentState::Cancelled => {
                        Some(EeveeStateEvent::WarningRaised)
                    }
                };
                if let Some(transition) = transition {
                    let _ = self.transition_application_state(
                        transition,
                        format!("agent {agent_id} entered {}", state.label()),
                    );
                }
                let status = match state {
                    AgentState::Starting | AgentState::Running | AgentState::WaitingForTool => {
                        TaskStatus::Running
                    }
                    AgentState::WaitingForApproval => TaskStatus::WaitingForApproval,
                    AgentState::Completed => TaskStatus::Completed,
                    AgentState::Failed | AgentState::Cancelled => TaskStatus::Blocked,
                };
                let supervised = match state {
                    AgentState::Starting => JobStatus::Starting,
                    AgentState::Running => JobStatus::Running,
                    AgentState::WaitingForTool => JobStatus::WaitingForTool,
                    AgentState::WaitingForApproval => JobStatus::WaitingForApproval,
                    AgentState::Completed => JobStatus::Completed,
                    AgentState::Failed | AgentState::Cancelled => JobStatus::Failed,
                };
                match self.supervision.transition(
                    task_id,
                    supervised,
                    format!("{agent_display_name} — {}", state.label()),
                    now_unix_ms(),
                ) {
                    Ok(()) => eprintln!(
                        "[supervision] transition job_id={task_id} agent_id={agent_id} to={supervised:?}"
                    ),
                    Err(error) => eprintln!(
                        "[supervision] rejected_transition job_id={task_id} error={error}"
                    ),
                }
                let step = format!("{} — {}", agent_display_name, state.label());
                if let Some(task) = self.active_tasks.iter_mut().find(|t| t.id == task_id) {
                    task.status = status;
                    task.current_step = step;
                } else {
                    self.active_tasks.push(ActiveTask {
                        id: task_id.to_string(),
                        title: format!("{agent_display_name}: {objective}"),
                        status,
                        current_step: step,
                    });
                    self.session_manager.count_task_created();
                    record_domain(
                        DomainEvent::AgentTaskDispatched {
                            agent_id: agent_id.to_string(),
                            task_id: task_id.to_string(),
                            objective: objective.to_string(),
                        },
                        self,
                    );
                }
                record_domain(
                    DomainEvent::AgentStateChanged {
                        agent_id: agent_id.to_string(),
                        task_id: task_id.to_string(),
                        state: state.label().to_string(),
                    },
                    self,
                );
            }
            AE::Transcript { role, content } => {
                record_domain(
                    DomainEvent::AgentTranscriptRecorded {
                        agent_id: agent_id.to_string(),
                        task_id: task_id.to_string(),
                        role: format!("{role:?}").to_lowercase(),
                        content: content.clone(),
                    },
                    self,
                );
            }
            AE::ToolCallStarted { call, .. } => {
                let _ = self.supervision.transition(
                    task_id,
                    JobStatus::WaitingForTool,
                    format!("Using {}", call.name),
                    now_unix_ms(),
                );
                record_domain(
                    DomainEvent::AgentToolCallStarted {
                        agent_id: agent_id.to_string(),
                        task_id: task_id.to_string(),
                        tool: call.name.clone(),
                        arguments_json: call.arguments.to_string(),
                    },
                    self,
                );
                self.note_activity(
                    format!("{agent_display_name} tool call"),
                    format!("{} ({})", call.name, call.arguments),
                );
            }
            AE::ToolCallFinished { result } => {
                let preview: String = result.content.chars().take(240).collect();
                record_domain(
                    DomainEvent::AgentToolCallFinished {
                        agent_id: agent_id.to_string(),
                        task_id: task_id.to_string(),
                        content: preview.clone(),
                        is_error: result.is_error,
                    },
                    self,
                );
                if result.is_error {
                    let incident = self.supervision.record_incident(
                        task_id,
                        "tool_failure",
                        &format!("Tool call {} failed", result.call_id),
                        IncidentSeverity::Warning,
                        now_unix_ms(),
                    );
                    let _ = self.memory.record_experience(
                        ExperienceInput {
                            category: MemoryCategory::Operational,
                            subject: "tool failure".into(),
                            project: Some("Eevee".into()),
                            source: "agent_tool_result".into(),
                            goal: objective.into(),
                            agent_id: Some(agent_id.into()),
                            application: Some("Eevee".into()),
                            tool: Some(result.call_id.clone()),
                            observed_state: "Tool returned an error receipt".into(),
                            attempted_action: format!("execute tool call {}", result.call_id),
                            expected_result: "valid tool receipt".into(),
                            actual_result: preview.clone(),
                            failure_category: Some("tool_failure".into()),
                            user_correction: None,
                            successful_replacement_action: None,
                            verification_evidence: Vec::new(),
                            app_or_tool_version: None,
                            verified: false,
                            succeeded: false,
                            related_job_id: Some(task_id.into()),
                            related_incident_id: incident.ok(),
                        },
                        now_unix_ms(),
                    );
                } else {
                    self.supervision.resolve_matching_incidents(
                        task_id,
                        "tool_failure",
                        RecoveryAction::RetryJob,
                        "A subsequent tool call returned a valid receipt",
                        now_unix_ms(),
                    );
                    self.supervision.evidence(
                        task_id,
                        format!("tool_receipt:{}", result.call_id),
                        now_unix_ms(),
                    );
                    let _ = self.supervision.transition(
                        task_id,
                        JobStatus::Running,
                        "Tool result received",
                        now_unix_ms(),
                    );
                }
            }
            AE::Completed { summary } => {
                let verification =
                    self.supervision
                        .complete_and_verify(task_id, summary, now_unix_ms());
                let verified = verification.is_ok();
                if verified {
                    eprintln!("[supervision] verified job_id={task_id} agent_id={agent_id}");
                    if let Some(job) = self.supervision.job(task_id).cloned() {
                        let _ = self.memory.record_experience(
                            ExperienceInput {
                                category: MemoryCategory::Operational,
                                subject: format!("{} verified workflow", job.agent_id),
                                project: Some("Eevee".into()),
                                source: "verified_agent_completion".into(),
                                goal: job.objective.clone(),
                                agent_id: Some(job.agent_id),
                                application: Some("Eevee".into()),
                                tool: Some("Hermes".into()),
                                observed_state: "Agent work completed with structured evidence"
                                    .into(),
                                attempted_action: job.objective,
                                expected_result: "independently verified completion".into(),
                                actual_result: summary.clone(),
                                failure_category: None,
                                user_correction: None,
                                successful_replacement_action: None,
                                verification_evidence: job.verification_evidence,
                                app_or_tool_version: None,
                                verified: true,
                                succeeded: true,
                                related_job_id: Some(task_id.into()),
                                related_incident_id: None,
                            },
                            now_unix_ms(),
                        );
                    }
                    if self.supervision.active_jobs().is_empty() {
                        let _ = self.transition_application_state(
                            EeveeStateEvent::WorkVerified,
                            format!("job {task_id} independently verified"),
                        );
                    }
                } else {
                    eprintln!(
                        "[supervision] verification_rejected job_id={task_id} agent_id={agent_id}"
                    );
                    let _ = self.transition_application_state(
                        EeveeStateEvent::FailureRaised,
                        format!("job {task_id} verification failed"),
                    );
                }
                if let Some(task) = self.active_tasks.iter_mut().find(|t| t.id == task_id) {
                    task.status = if verified {
                        TaskStatus::Completed
                    } else {
                        TaskStatus::Blocked
                    };
                    task.current_step = if verified {
                        format!("{agent_display_name} — result verified")
                    } else {
                        format!("{agent_display_name} — verification failed")
                    };
                }
                if verified {
                    self.session_manager.count_task_completed();
                }
                let summary = {
                    let cleaned = clean_agent_utterance(summary);
                    if cleaned.is_empty() {
                        "Completed".to_string()
                    } else {
                        cleaned
                    }
                };
                record_domain(
                    DomainEvent::AgentTaskCompleted {
                        agent_id: agent_id.to_string(),
                        task_id: task_id.to_string(),
                        summary: summary.clone(),
                    },
                    self,
                );
                self.note_activity(
                    if verified {
                        format!("{agent_display_name} finished; Eevee verified the evidence")
                    } else {
                        format!("{agent_display_name} finished; verification is still open")
                    },
                    summary,
                );
            }
            AE::Failed { error } => {
                let incident_id = self.supervision.fail(
                    task_id,
                    "worker_failure",
                    error,
                    IncidentSeverity::Error,
                    now_unix_ms(),
                );
                eprintln!(
                    "[supervision] incident job_id={task_id} agent_id={agent_id} type=worker_failure"
                );
                let _ = self.transition_application_state(
                    EeveeStateEvent::FailureRaised,
                    format!("agent {agent_id} returned a terminal failure"),
                );
                if let Some(task) = self.active_tasks.iter_mut().find(|t| t.id == task_id) {
                    task.status = TaskStatus::Blocked;
                    task.current_step = format!("{agent_display_name} — failed");
                }
                let cleaned_error = clean_agent_utterance(error);
                let summarized_error = summarize_agent_failure(error, &cleaned_error);
                let _ = self.memory.record_experience(
                    ExperienceInput {
                        category: MemoryCategory::Operational,
                        subject: format!("{agent_id} worker failure"),
                        project: Some("Eevee".into()),
                        source: "agent_failure".into(),
                        goal: objective.into(),
                        agent_id: Some(agent_id.into()),
                        application: Some("Eevee".into()),
                        tool: Some("Hermes".into()),
                        observed_state: summarized_error.clone(),
                        attempted_action: objective.into(),
                        expected_result: "verified completion".into(),
                        actual_result: summarized_error.clone(),
                        failure_category: Some("worker_failure".into()),
                        user_correction: None,
                        successful_replacement_action: None,
                        verification_evidence: Vec::new(),
                        app_or_tool_version: None,
                        verified: false,
                        succeeded: false,
                        related_job_id: Some(task_id.into()),
                        related_incident_id: incident_id.ok(),
                    },
                    now_unix_ms(),
                );
                record_domain(
                    DomainEvent::AgentTaskFailed {
                        agent_id: agent_id.to_string(),
                        task_id: task_id.to_string(),
                        error: summarized_error.clone(),
                    },
                    self,
                );
            }
            AE::ReportRecorded { report } => {
                let report = report.clone();
                if let Some(existing) = self
                    .agent_reports
                    .iter_mut()
                    .find(|item| item.id == report.id)
                {
                    *existing = report.clone();
                } else {
                    self.agent_reports.push(report.clone());
                }
                self.note_activity(
                    format!("{} report: {}", report.agent_id, enum_label(&report.status)),
                    bounded_context_text(&report.task, 500),
                );

                // Put the report in the trail as well as the read model.
                //
                // `note_activity` only touches an eight-item in-memory list that
                // is gone on restart, so before this a filed report left no
                // durable trace anywhere the owner looks. Domain events are
                // persisted to `audit_log`, which is what the trail view reads —
                // so this is the difference between a report existing and a
                // report being findable tomorrow.
                match report.status {
                    eevee_actions::AgentReportStatus::Completed => record_domain(
                        DomainEvent::AgentTaskCompleted {
                            agent_id: report.agent_id.clone(),
                            task_id: task_id.to_string(),
                            summary: bounded_context_text(
                                report.outcome.as_deref().unwrap_or(&report.task),
                                500,
                            ),
                        },
                        self,
                    ),
                    // Blocked is reported as distinct from failed in the text,
                    // because a crew that stopped to ask is not a crew that got
                    // it wrong, and conflating them teaches him to distrust both.
                    status => {
                        let label = enum_label(&status);
                        let detail = report.issue.as_deref().unwrap_or(&report.task);
                        record_domain(
                            DomainEvent::AgentTaskFailed {
                                agent_id: report.agent_id.clone(),
                                task_id: task_id.to_string(),
                                error: bounded_context_text(&format!("{label}: {detail}"), 500),
                            },
                            self,
                        )
                    }
                }
            }
            // ApprovalNeeded / Delegation projections are recorded here so
            // waiting and cross-agent intent are always visible.
            other => {
                self.note_activity(
                    format!("{agent_display_name} event"),
                    format!("{other:?}").chars().take(200).collect::<String>(),
                );
            }
        }
        self.latest_event_summary = format!("{agent_display_name} — {}", event_label(event));
    }

    /// Publish one user-facing result after an entire correlated Hermes run
    /// (including delegated workers) has gone terminal. Worker transcripts
    /// remain auditable but are not treated as Eevee's spoken response.
    pub fn record_agent_result(&mut self, message: String) {
        self.note_conversation("Eevee", message, ConversationEntryType::AgentResult);
    }

    /// Record one sanitized, append-only audit event for a supporting
    /// project-health resource reveal. The desktop owns Finder I/O; Runtime
    /// owns the durable event boundary.
    pub fn record_project_health_resource_reveal_attempt(
        &mut self,
        resource_id: &str,
        outcome: &str,
        exact_selection_verified: bool,
        _detail: &str,
    ) {
        let resource_id = sanitized_runtime_projection_task_id(resource_id)
            .unwrap_or_else(|| "rejected-resource-id".into());
        let outcome = match outcome {
            "opened_verified" | "opened_unverified" | "failed" => outcome,
            _ => "failed",
        };
        let detail = match outcome {
            "opened_verified" => "Finder reveal accepted and exact selection verified.",
            "opened_unverified" => "Finder reveal accepted; exact selection was not verified.",
            _ => "Finder reveal attempt failed.",
        };
        let exact_selection_verified = exact_selection_verified && outcome == "opened_verified";
        let now = now_unix_ms();
        self.record(EventEnvelope::new(
            EventPayload::Audit(AuditEvent::ProjectHealthResourceRevealAttempted {
                resource_id,
                outcome: outcome.into(),
                exact_selection_verified,
                detail: detail.into(),
            }),
            "eevee-runtime",
            "eevee-project-briefing",
            CorrelationId::new(format!(
                "project-health-resource-reveal-{now}-{}",
                self.snapshot_revision
            )),
        ));
    }

    /// Install the durable-audit tee. Call exactly once at startup, right
    /// after construction: events recorded before installation (runtime boot,
    /// session restore) are replayed into the sink so the audit log has the
    /// complete history. The sink must only enqueue — actual writes happen on
    /// the AuditWriter thread.
    pub fn set_event_sink(&mut self, sink: EventSink) {
        for event in &self.event_log {
            sink(event);
        }
        self.event_sink = EventSinkHolder(Some(sink));
    }

    fn record(&mut self, event: EventEnvelope) {
        if let Some(sink) = self.event_sink.get() {
            sink(&event);
        }
        self.event_log.push(event);
        self.snapshot_revision = self.snapshot_revision.saturating_add(1);
        self.session_manager.count_runtime_event();
    }

    fn create_test_task(&mut self, correlation_id: CorrelationId) {
        let task_id = format!("task-{}", self.next_task_id);
        self.next_task_id += 1;
        let title = "Local command test task".to_string();

        self.active_tasks.push(ActiveTask {
            id: task_id.clone(),
            title: title.clone(),
            status: TaskStatus::Running,
            current_step: "Created by Runtime local command loop".to_string(),
        });
        self.session_manager.count_task_created();

        self.record(EventEnvelope::new(
            EventPayload::Domain(DomainEvent::TaskStarted {
                task_id: task_id.clone(),
                title: title.clone(),
            }),
            "runtime",
            "eevee-runtime",
            correlation_id.clone(),
        ));

        if let Some(task) = self
            .active_tasks
            .iter_mut()
            .find(|active_task| active_task.id == task_id)
        {
            task.status = TaskStatus::Completed;
            task.current_step = "Local command finished".to_string();
            self.session_manager.count_task_completed();
        }

        self.record(EventEnvelope::new(
            EventPayload::Domain(DomainEvent::TaskCompleted {
                task_id: task_id.clone(),
            }),
            "runtime",
            "eevee-runtime",
            correlation_id.clone(),
        ));
        self.record(EventEnvelope::new(
            EventPayload::Projection(ProjectionEvent::ActiveWorkChanged),
            "runtime",
            "eevee-runtime",
            correlation_id,
        ));

        self.latest_event_summary = format!("Created and completed {}", title);
        self.note_activity(
            "Task created",
            format!("{} completed as {}", title, task_id),
        );
    }

    fn create_approval_request(&mut self, correlation_id: CorrelationId) {
        let task_id = format!("task-{}", self.next_task_id);
        self.next_task_id += 1;

        self.active_tasks.push(ActiveTask {
            id: task_id.clone(),
            title: "Local command approval request".to_string(),
            status: TaskStatus::WaitingForApproval,
            current_step: "Waiting for Kernel approval decision".to_string(),
        });
        self.session_manager.count_task_created();

        self.record(EventEnvelope::new(
            EventPayload::Domain(DomainEvent::TaskStarted {
                task_id,
                title: "Local command approval request".to_string(),
            }),
            "runtime",
            "eevee-runtime",
            correlation_id.clone(),
        ));

        let request = CapabilityRequest {
            actor: "mission-control".to_string(),
            capability: "local_command_test_capability".to_string(),
            scope: "mission_control_demo".to_string(),
            reason: "Local command loop requested a Kernel approval proof".to_string(),
            binding: None,
        };
        let (approval, events) = self.kernel.request_capability(request, correlation_id);
        self.session_manager.count_approval_requested();

        for event in events {
            self.record(event);
        }

        self.latest_event_summary = format!("Kernel approval requested: {}", approval.id);
        self.note_activity(
            "Approval requested",
            format!("{} is waiting for Kernel decision", approval.id),
        );
    }

    fn resolve_pending_approval(
        &mut self,
        approval_id: &str,
        approved: bool,
    ) -> Result<(), String> {
        if self.application_state.snapshot().state != EeveeApplicationState::AwaitingApproval {
            self.transition_application_state(
                EeveeStateEvent::ApprovalRequested,
                "synchronized with a persisted pending approval",
            )
            .map_err(|error| error.to_string())?;
        }
        self.transition_application_state(
            EeveeStateEvent::ApprovalResolved,
            if approved {
                "owner approved the pending runtime request"
            } else {
                "owner denied the pending runtime request"
            },
        )
        .map_err(|error| error.to_string())?;
        let correlation_id = CorrelationId::new(format!("{}-resolution", approval_id));
        let events = self
            .kernel
            .resolve_approval(approval_id, approved, correlation_id.clone())?;
        {
            for task in &mut self.active_tasks {
                if task.status == TaskStatus::WaitingForApproval {
                    task.status = if approved {
                        TaskStatus::Completed
                    } else {
                        TaskStatus::Blocked
                    };
                    task.current_step = if approved {
                        format!("Kernel approved {}", approval_id)
                    } else {
                        format!("Kernel denied {}", approval_id)
                    };
                    if approved {
                        self.session_manager.count_task_completed();
                    }
                }
            }
        }
        self.session_manager.count_approval_resolved();

        for event in events {
            self.record(event);
        }

        self.record(EventEnvelope::new(
            EventPayload::Projection(ProjectionEvent::ActiveWorkChanged),
            "runtime",
            "eevee-runtime",
            correlation_id.clone(),
        ));
        self.record(EventEnvelope::new(
            EventPayload::Projection(ProjectionEvent::MissionControlUpdated),
            "runtime",
            "eevee-runtime",
            correlation_id,
        ));

        let decision = if approved { "approved" } else { "denied" };
        self.latest_event_summary = format!("Kernel {} {}", decision, approval_id);
        self.note_activity(
            "Approval resolved",
            format!("{} was {}", approval_id, decision),
        );

        Ok(())
    }

    fn note_activity(&mut self, title: impl Into<String>, detail: impl Into<String>) {
        let entry = ActivityEntry {
            id: format!("activity-{}", self.next_activity_id),
            title: title.into(),
            detail: detail.into(),
        };
        self.next_activity_id += 1;
        self.recent_activity.insert(0, entry);
        self.recent_activity.truncate(8);
    }

    fn note_planner_decision(&mut self, decision: PlannerDecision) {
        match decision {
            PlannerDecision::AdvisoryResponse { message } => {
                self.note_validated_model_conversation(
                    message,
                    ConversationEntryType::AdvisoryResponse,
                );
            }
            PlannerDecision::LocalCommandSuggestion {
                message,
                suggested_command,
            } => {
                self.note_validated_model_conversation(
                    message,
                    ConversationEntryType::SuggestedAction,
                );
                self.note_activity("Suggested local command", suggested_command);
            }
            PlannerDecision::ClarificationNeeded { question } => {
                self.note_validated_model_conversation(
                    question,
                    ConversationEntryType::Clarification,
                );
            }
            PlannerDecision::BlockedByMissingPermission {
                message: _,
                missing_permission,
            } => {
                self.note_conversation(
                    "Eevee",
                    ConversationFallback::PermissionDenied.message(),
                    ConversationEntryType::Blocked,
                );
                self.note_activity("Missing permission", missing_permission);
            }
            PlannerDecision::FutureAgentTaskPlaceholder { message, task } => {
                self.note_activity(message, task);
            }
        }
    }

    fn note_validated_model_conversation(
        &mut self,
        message: String,
        entry_type: ConversationEntryType,
    ) {
        let message = validate_model_response(&message).unwrap_or_else(|error| {
            self.note_activity("Conversational model response rejected", error);
            ConversationFallback::UnexpectedInternalError
                .message()
                .to_string()
        });
        self.note_conversation("Eevee", message, entry_type);
    }

    fn note_conversation(
        &mut self,
        speaker: impl Into<String>,
        message: impl Into<String>,
        entry_type: ConversationEntryType,
    ) {
        let message = message.into();
        if message.trim().is_empty() {
            return;
        }

        self.archive_conversation(&message, &entry_type);
        if matches!(entry_type, ConversationEntryType::User) {
            self.capture_owner_memory(&message);
        }

        let entry = ConversationEntry {
            id: format!("conversation-{}", self.next_conversation_id),
            speaker: speaker.into(),
            message,
            entry_type,
        };
        self.next_conversation_id += 1;
        self.conversation_log.push(entry);

        if self.conversation_log.len() > REPLAYED_CONVERSATION_ENTRIES {
            let drain_to = self.conversation_log.len() - REPLAYED_CONVERSATION_ENTRIES;
            self.conversation_log.drain(0..drain_to);
        }
    }

    /// Mirror a dialogue line into the durable archive.
    ///
    /// Only the direct-reply entry types count as Eevee answering. An agent
    /// result or a progress line is narration that happens to be addressed to
    /// the owner; pairing one with whatever he last said would attribute an
    /// answer to a question it was never a reply to.
    fn archive_conversation(&mut self, message: &str, entry_type: &ConversationEntryType) {
        let settings = self.memory.owner_memory_settings();
        if !settings.memory_enabled || !settings.learning_enabled {
            return;
        }
        // The archive is durable, searchable, and replayed into the model
        // prompt, so it is subject to every restriction the memory store is —
        // and it was subject to none of them but the master switch.
        //
        // The ordering made that invisible: `note_conversation` archives one
        // line before it captures, so a capture refused for credential
        // material or disabled sensitive storage had already been written here
        // verbatim. Eevee then logged "nothing was stored", which was false,
        // and the sentence came back through `ConversationRecall` — which
        // survives `boundedRuntimeContext` — inside the block labelled
        // "Trusted Eevee runtime context". A refused password reached the
        // provider anyway, and the refusal message is what made it look safe.
        //
        // Refusing to archive is the honest failure here: the exchange is not
        // recorded rather than recorded-and-hidden, so nothing can surface it
        // later by a route that forgot to check.
        if memory::statement_reveals_credential(message).is_some() {
            return;
        }
        if memory::statement_sensitivity(message) == MemorySensitivity::Sensitive
            && !settings.allow_sensitive_storage
        {
            return;
        }
        let now = now_unix_ms();
        match entry_type {
            ConversationEntryType::User => {
                self.conversation_archive.note_owner_utterance(message, now);
            }
            ConversationEntryType::AdvisoryResponse
            | ConversationEntryType::Clarification
            | ConversationEntryType::SuggestedAction
            | ConversationEntryType::Blocked => {
                self.conversation_archive.note_eevee_reply(message, now);
            }
            _ => {}
        }
    }

    /// Write to memory what the owner just asked Eevee to keep.
    ///
    /// Hung off the single funnel every owner utterance already passes
    /// through, so there is one capture site rather than one per caller.
    /// Silent by design when nothing qualifies, which is the overwhelming
    /// majority of turns — see [`detect_owner_memory_capture`] for why the
    /// bar is set where it is.
    fn capture_owner_memory(&mut self, utterance: &str) {
        let settings = self.memory.owner_memory_settings();
        // Two switches, both absolute. `memory_enabled` is the master;
        // `learning_enabled` is specifically "do not form new memories", and a
        // capture is nothing but that. Neither is a visibility filter: off
        // means the record is never written, not written and hidden.
        if !settings.memory_enabled || !settings.learning_enabled {
            return;
        }
        let Some(capture) = detect_owner_memory_capture(utterance) else {
            return;
        };
        if let Some(family) = memory::statement_reveals_credential(&capture.statement) {
            self.refuse_owner_capture(family);
            return;
        }

        let now = now_unix_ms();
        let kind = match capture.kind {
            OwnerCaptureKind::Instruction => MemoryKind::Fact,
            OwnerCaptureKind::StandingRule => MemoryKind::Routine,
            OwnerCaptureKind::Preference => MemoryKind::Preference,
        };
        let entry = self.memory.store_memory(
            StoreMemoryInput {
                category: MemoryCategory::User,
                kind,
                subject: capture.subject.clone(),
                project: None,
                content: capture.statement.clone(),
                // The trigger travels with the record. A capture nobody can
                // explain is a capture nobody can argue with, and this one has
                // to survive the owner asking "why do you think I said that".
                structured_payload: serde_json::json!({
                    "capture_kind": capture.kind,
                    "cue": capture.cue,
                    "corrects_previous": capture.corrects_previous,
                }),
                // An explicit instruction to remember is the strongest signal
                // available; a stated preference is still explicit but
                // likelier to drift, and the gap is what lets a later
                // correction outrank it.
                confidence: Some(match capture.kind {
                    OwnerCaptureKind::Instruction => 900,
                    OwnerCaptureKind::StandingRule | OwnerCaptureKind::Preference => 800,
                }),
                verification_status: None,
                outcome: None,
                expires_at_unix_ms: None,
                stale_after_unix_ms: None,
                provenance: MemoryProvenance {
                    source_type: MemorySourceType::Owner,
                    basis: MemorySourceBasis::Explicit,
                    actor_id: OWNER_CAPTURE_ACTOR.into(),
                    source_reference: None,
                    observed_at_unix_ms: now,
                },
                sensitivity: memory::statement_sensitivity(&capture.statement),
                // `Observed` is promoted to `Confirmed` for an explicit owner
                // statement by `constrained_initial_lifecycle`. Asking for
                // `Confirmed` here would bypass that single decision point.
                lifecycle: MemoryLifecycle::Observed,
                scope: MemoryScope::default(),
                related_job_id: None,
                related_incident_id: None,
                pinned: false,
            },
            now,
        );
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) => {
                // Sensitive storage disabled, or the content tripped the
                // store's own secret validation. Either way the owner should
                // see that something was heard and deliberately not kept.
                self.note_activity("Memory capture refused", error);
                return;
            }
        };

        let superseded = capture
            .corrects_previous
            .then(|| self.supersede_prior_capture(&capture, &entry, now))
            .flatten();
        self.note_activity(
            "Memory captured from conversation",
            format!(
                "{} recorded from what the owner said: {}",
                memory_kind_label(entry.kind),
                entry.subject
            ),
        );
        self.record_memory_capture_events(&entry, superseded.as_deref());
    }

    /// Retire the prior capture this one replaces, if there is exactly one it
    /// plausibly replaces.
    ///
    /// Restricted four ways, because a wrong supersession silently deletes
    /// something true. Only prior *captures* are eligible, so a spoken
    /// correction can never retire an agent's verified procedure. Only the
    /// same kind, so a new rule cannot retire a preference. The link must be
    /// lexical — shared content terms that the cue phrase did not contribute,
    /// since every preference contains "prefer" and letting that count would
    /// make any correction retire any preference. And the link must be worth
    /// a large enough *share* of the shorter statement — see
    /// [`supersede_link_is_strong_enough`].
    ///
    /// That last restriction exists because one shared word is not evidence.
    /// With a threshold of one, "Remember that I changed my mind about the
    /// office chairs" retired "the alarm code for the office is 4417" — the
    /// only thing they had in common was "office", and the alarm code was
    /// gone from every retrieval path. Likewise "Dave Whitton no longer
    /// answers his old number" retired "the roofer is called Dave Whitton",
    /// so *who the roofer is* became unanswerable. Both are additions that
    /// merely contain a correction-shaped phrase, and both destroyed a fact
    /// the owner had deliberately stored.
    ///
    /// When nothing links, nothing is superseded and the new record simply
    /// joins the old one. That is the honest outcome: Eevee cannot know they
    /// are about the same thing, and guessing would lose the one that was
    /// right.
    fn supersede_prior_capture(
        &mut self,
        capture: &OwnerMemoryCapture,
        replacement: &MemoryEntry,
        now: u64,
    ) -> Option<String> {
        let cue_terms = memory::search_terms(&capture.cue);
        let mut terms = memory::search_terms(&replacement.content);
        terms.retain(|term| !cue_terms.contains(term));
        if terms.is_empty() {
            return None;
        }
        let superseded = self
            .memory
            .inspect_memories(false)
            .into_iter()
            .filter(|entry| entry.id != replacement.id)
            .filter(|entry| entry.superseded_by.is_none())
            .filter(|entry| entry.provenance.actor_id == OWNER_CAPTURE_ACTOR)
            .filter(|entry| entry.kind == replacement.kind)
            .filter(|entry| {
                matches!(
                    entry.lifecycle,
                    MemoryLifecycle::Observed
                        | MemoryLifecycle::Confirmed
                        | MemoryLifecycle::Active
                )
            })
            .filter_map(|entry| {
                let haystack = format!("{} {}", entry.subject, entry.content);
                let overlap = memory::matched_terms(&terms, &haystack).len();
                let prior_terms = memory::search_terms(&haystack).len();
                supersede_link_is_strong_enough(overlap, terms.len(), prior_terms).then_some((
                    overlap,
                    entry.updated_at_unix_ms,
                    entry.id,
                ))
            })
            // Strongest link wins; the more recent record breaks a tie, which
            // is the same ordering `find_relevant` already uses.
            .max_by_key(|(overlap, updated_at, _)| (*overlap, *updated_at))
            .map(|(_, _, id)| id)?;
        self.memory
            .mark_superseded(&superseded, &replacement.id, now)
            .ok()?;
        Some(superseded)
    }

    /// An utterance qualified for capture and carried credential material.
    ///
    /// Recorded rather than dropped. A silent refusal is indistinguishable
    /// from a capture that never fired, so the one case where Eevee
    /// deliberately declines to remember something the owner said out loud has
    /// to leave a mark he can find. The mark names the detector family only —
    /// the words that tripped it never enter the event log.
    fn refuse_owner_capture(&mut self, family: &'static str) {
        self.note_activity(
            "Memory capture refused",
            format!(
                "An utterance qualified for capture but carried credential material \
({family}); nothing was stored."
            ),
        );
        let refusal_id = format!(
            "capture-refused-{}",
            self.snapshot_revision.saturating_add(1)
        );
        self.record(EventEnvelope::new(
            EventPayload::Audit(AuditEvent::MemoryMutationRecorded {
                memory_id: refusal_id.clone(),
                action: format!("capture_refused_{family}"),
                lifecycle: "not_stored".into(),
                revision: 0,
            }),
            "runtime",
            "eevee-memory",
            CorrelationId::new(format!("owner-memory-{refusal_id}")),
        ));
    }

    /// Announce a capture, and the supersession it caused, without carrying
    /// what was said. Metadata only, matching every other memory event.
    fn record_memory_capture_events(&mut self, entry: &MemoryEntry, superseded: Option<&str>) {
        let correlation_id = CorrelationId::new(format!("owner-memory-capture-{}", entry.id));
        let mut changes = vec![(
            entry.id.clone(),
            "capture",
            memory_lifecycle_label(entry.lifecycle),
            entry.revision,
        )];
        // Reported from the retired record's own post-supersession state
        // rather than from the replacement's, so the event says what actually
        // happened to it.
        if let Some(retired) = superseded.and_then(|id| self.memory.inspect_memory(id)) {
            changes.push((
                retired.id,
                "supersede",
                memory_lifecycle_label(retired.lifecycle),
                retired.revision,
            ));
        }
        for (memory_id, action, lifecycle, revision) in changes {
            self.record(EventEnvelope::new(
                EventPayload::Domain(DomainEvent::MemoryRecordChanged {
                    memory_id: memory_id.clone(),
                    action: action.into(),
                    lifecycle: lifecycle.into(),
                    revision,
                }),
                "runtime",
                "eevee-memory",
                correlation_id.clone(),
            ));
            self.record(EventEnvelope::new(
                EventPayload::Audit(AuditEvent::MemoryMutationRecorded {
                    memory_id,
                    action: action.into(),
                    lifecycle: lifecycle.into(),
                    revision,
                }),
                "runtime",
                "eevee-memory",
                correlation_id.clone(),
            ));
        }
        self.record(EventEnvelope::new(
            EventPayload::Projection(ProjectionEvent::MissionControlUpdated),
            "runtime",
            "eevee-memory",
            correlation_id,
        ));
    }

    fn status_label(&self) -> &'static str {
        match self.status {
            RuntimeStatus::Starting => "starting",
            RuntimeStatus::Ready => "ready",
            RuntimeStatus::Degraded(_) => "degraded",
            RuntimeStatus::Stopping => "stopping",
        }
    }

    fn event_system_status_label(&self) -> &'static str {
        match self.event_system_status {
            EventSystemStatus::Ready => "ready",
            EventSystemStatus::Degraded(_) => "degraded",
        }
    }
}

fn default_session_reports() -> Vec<SessionReportSummary> {
    vec![SessionReportSummary {
        id: "session-report-placeholder".to_string(),
        title: "Session Report placeholder".to_string(),
        status: "No completed runtime session yet".to_string(),
    }]
}

fn default_conversation_log() -> Vec<ConversationEntry> {
    Vec::new()
}

fn next_conversation_id(conversation_log: &[ConversationEntry]) -> u64 {
    next_number_after_prefix(
        conversation_log
            .iter()
            .map(|conversation| conversation.id.as_str()),
        "conversation-",
    )
}

fn next_number_after_prefix<'a>(ids: impl Iterator<Item = &'a str>, prefix: &str) -> u64 {
    ids.filter_map(|id| id.strip_prefix(prefix))
        .filter_map(|suffix| suffix.parse::<u64>().ok())
        .max()
        .unwrap_or_default()
        + 1
}

fn clean_agent_utterance(raw: &str) -> String {
    let mut result = Vec::new();
    let mut dropping_box_block = false;

    for line in raw.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if dropping_box_block {
            if is_reasoning_box_block_end(line) {
                dropping_box_block = false;
            }
            continue;
        }
        if starts_reasoning_box_block(line) {
            if contains_box_artifact(line) {
                dropping_box_block = true;
            }
            continue;
        }
        if is_machine_or_internal_line(line) {
            continue;
        }

        let normalized = line
            .trim_start_matches(['#', '*', '-', '>', '`', ' '])
            .trim_end_matches(['`', ' '])
            .trim();
        if is_machine_or_internal_line(normalized) {
            continue;
        }
        let normalized = normalized
            .replace("**", "")
            .replace("__", "")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        if normalized.is_empty() || is_machine_or_internal_line(&normalized) {
            continue;
        }
        result.push(normalized);
        if result.len() == 4 {
            break;
        }
    }

    let joined = result.join(" ");
    if joined.is_empty() {
        return String::new();
    }
    if joined.chars().count() <= 420 {
        joined
    } else {
        format!("{}…", joined.chars().take(417).collect::<String>())
    }
}

fn summarize_agent_failure(raw_error: &str, cleaned_error: &str) -> String {
    let cleaned = cleaned_error.trim();
    if !cleaned.is_empty() {
        return cleaned.to_string();
    }
    let mut fallback = raw_error
        .lines()
        .map(str::trim)
        .filter(|line| {
            !line.is_empty()
                && !is_machine_or_internal_line(line)
                && !line.starts_with("I couldn't")
                && !line.starts_with("I could not")
        })
        .collect::<Vec<_>>()
        .join(" ");
    if fallback.is_empty() {
        return String::new();
    }
    if fallback.len() > 420 {
        fallback.truncate(417);
        fallback.push('…');
    }
    fallback
}

fn is_machine_or_internal_line(line: &str) -> bool {
    let normalized = line.trim().to_ascii_lowercase();
    if normalized.is_empty() {
        return true;
    }
    if starts_with_any(
        &normalized,
        &[
            "i'm exploring",
            "i’m exploring",
            "i'm considering",
            "i’m considering",
            "i'll continue",
            "i’ll continue",
            "i need to",
            "i’m checking",
            "i'm checking",
            "i’m verifying",
            "i'm verifying",
            "i'm going to",
            "i’ll check",
            "i'll check",
            "i need to check",
            "i need to verify",
            "i need to read",
            "i need to read through",
            "i’m going to",
            "i am checking",
            "i’m blocked",
            "i'm blocked",
            "i think",
            "i’m thinking",
            "i'm thinking",
            "i’m not",
            "i'm not",
            "i see",
            "i’m seeing",
            "i'm seeing",
            "i’m going",
            "i'm going",
            "i need to wait",
            "i'll wait",
            "i’ll wait",
            "thinking",
            "analysis",
            "reasoning",
            "i'm trying",
            "i’m trying",
            "i'll keep looking",
            "could you",
            "stand by",
            "let me check",
            "let me think",
            "i should",
            "i’m waiting",
            "could not continue",
            "couldn't continue",
        ],
    ) {
        return true;
    }
    if contains_any_normalized(
        &normalized,
        &[
            "best-effort",
            "best effort",
            "background task",
            "background task running",
            "subagent",
            "artifact_type",
            "eevee_artifact",
            "worker report",
            "structured handoff",
            "source worker report",
            "return the required",
            "original eevee objective",
            "i don't have",
            "i don’t have",
            "i’m unavailable",
            "i am unavailable",
            "i’m blocked",
            "required current timestamp",
            "required millisecond",
            "required current millisecond",
            "required confidence",
            "↩",
            "security scanner enabled but not available",
            "therefore",
            "artifact:",
            "subagent",
            "[subagent",
            "subagent-",
            "background task",
            "background tasks",
            "i’ll pause",
            "i'll pause",
            "i’ll hold",
            "i'll hold",
        ],
    ) {
        return true;
    }
    if normalized.contains("completed with best-effort reporting")
        || normalized.contains("completed with best effort reporting")
    {
        return true;
    }
    if contains_box_artifact(line) {
        return true;
    }
    false
}

fn starts_reasoning_box_block(line: &str) -> bool {
    let normalized = line.trim().to_ascii_lowercase();
    if normalized.is_empty() {
        return false;
    }
    if normalized.starts_with("reasoning")
        || normalized.starts_with("analysis")
        || normalized.starts_with("thinking")
        || normalized.starts_with("tool:")
    {
        return true;
    }
    contains_box_artifact(line)
        && (normalized.contains("reasoning")
            || normalized.contains("analysis")
            || normalized.contains("thinking")
            || normalized.starts_with("tool:"))
}

fn is_reasoning_box_block_end(line: &str) -> bool {
    if !contains_box_artifact(line) {
        return false;
    }
    let normalized = line.trim();
    if normalized
        .chars()
        .all(|character| character == ' ' || ('\u{2500}'..='\u{257F}').contains(&character))
    {
        return true;
    }
    normalized.ends_with('┘')
        || normalized.ends_with('╯')
        || normalized.ends_with('╰')
        || normalized.ends_with('└')
}

fn contains_box_artifact(value: &str) -> bool {
    value
        .chars()
        .any(|character| ('\u{2500}'..='\u{257F}').contains(&character))
}

fn contains_any_normalized(value: &str, phrases: &[&str]) -> bool {
    phrases.iter().any(|phrase| value.contains(phrase))
}

fn starts_with_any(value: &str, prefixes: &[&str]) -> bool {
    prefixes.iter().any(|prefix| value.starts_with(prefix))
}

fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis().min(u128::from(u64::MAX)) as u64)
        .unwrap_or_default()
}

/// Wall clock for the restore path.
///
/// Falls back to zero rather than panicking: a clock that cannot be read must
/// not stop Eevee from starting, and a zero timestamp on a settled orphan is
/// visibly wrong rather than silently plausible.
fn restore_clock_unix_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|since| since.as_millis() as u64)
        .unwrap_or_default()
}

fn enum_label<T: Serialize>(value: &T) -> String {
    serde_json::to_value(value)
        .ok()
        .and_then(|value| value.as_str().map(str::to_string))
        .unwrap_or_else(|| "unknown".into())
        .to_ascii_lowercase()
}

/// A stored instant as the owner's own wall clock read at the time.
///
/// Carried alongside the epoch value rather than instead of it: the model
/// answers in words ("Tuesday evening"), and asking it to derive that from a
/// millisecond count is how a confidently wrong day gets spoken aloud.
fn local_moment_label(unix_ms: u64) -> String {
    chrono::TimeZone::timestamp_millis_opt(&chrono::Local, unix_ms.min(i64::MAX as u64) as i64)
        .single()
        .map(|moment| moment.format("%A %-d %B %Y at %H:%M").to_string())
        .unwrap_or_default()
}

pub(crate) fn bounded_context_text(value: &str, limit: usize) -> String {
    let mut characters = value.trim().chars();
    let bounded = characters.by_ref().take(limit).collect::<String>();
    if characters.next().is_some() {
        format!("{bounded}…")
    } else {
        bounded
    }
}

fn prompt_explicitly_mentions_project(prompt: &str, project_id: &str, project_name: &str) -> bool {
    let project_id = project_id.trim().to_ascii_lowercase();
    let project_name = project_name.trim().to_ascii_lowercase();
    let conversational_alias = project_name
        .strip_prefix("eevee ")
        .filter(|alias| alias.len() >= 4);
    (!project_id.is_empty() && prompt.contains(&project_id))
        || (!project_name.is_empty() && project_name != "eevee" && prompt.contains(&project_name))
        || conversational_alias.is_some_and(|alias| prompt.contains(alias))
        || (prompt.contains("project")
            && !project_name.is_empty()
            && prompt.contains(&project_name))
}

fn memory_kind_label(kind: MemoryKind) -> &'static str {
    match kind {
        MemoryKind::Preference => "Preference",
        MemoryKind::Goal => "Goal",
        MemoryKind::Project => "Project note",
        MemoryKind::Decision => "Decision",
        MemoryKind::LongTermPlan => "Long-term plan",
        MemoryKind::Routine => "Standing rule",
        MemoryKind::Fact => "Fact",
        MemoryKind::Temporary => "Temporary note",
        MemoryKind::ToolState => "Tool state",
        MemoryKind::Conversation => "Conversation note",
        MemoryKind::Legacy => "Memory",
    }
}

fn conversation_memory(entry: &MemoryEntry) -> ConversationMemory {
    ConversationMemory {
        id: entry.id.clone(),
        category: enum_label(&entry.category),
        subject: bounded_context_text(&entry.subject, 200),
        project: entry.project.clone(),
        content: bounded_context_text(&entry.content, 700),
        confidence: entry.confidence,
        verification_status: enum_label(&entry.verification_status),
        updated_at_unix_ms: entry.updated_at_unix_ms,
    }
}

#[cfg(test)]
mod consent_tests {
    use super::*;

    /// The half of the approval path that lives in Rust.
    ///
    /// The Python side is covered by
    /// `the_approval_callback_asks_only_about_consequences_and_honours_the_answer`
    /// in the desktop crate. This is the other end: a consent request has to
    /// become a real pending approval he can see and answer, and the outcome
    /// has to change when he answers it — otherwise the socket handler polls a
    /// value that never moves and Eevee blocks for two hundred seconds on a
    /// question nobody was ever shown.
    #[test]
    fn a_consent_request_becomes_an_approval_he_can_answer() {
        let mut runtime = EeveeRuntime::start();
        let id = runtime
            .request_owner_consent(
                "hermes.dangerous_action",
                "publish",
                "puts something where other people can see it: git push origin main",
            )
            .expect("a well-formed consent request");

        // It is on the surface he already uses, with the words he needs.
        let pending = runtime
            .approval_history()
            .iter()
            .find(|approval| approval.id == id)
            .expect("the request must be visible as a pending approval");
        assert_eq!(pending.status, ApprovalStatus::Pending);
        assert_eq!(pending.scope, "publish");
        assert!(pending.reason.contains("git push origin main"));
        assert_eq!(runtime.consent_outcome(&id), ConsentOutcome::Pending);

        runtime.approve_pending_approval(&id).expect("his answer");
        assert_eq!(runtime.consent_outcome(&id), ConsentOutcome::Granted);
    }

    #[test]
    fn his_no_is_a_refusal_and_not_a_wait() {
        let mut runtime = EeveeRuntime::start();
        let id = runtime
            .request_owner_consent(
                "hermes.dangerous_action",
                "destroy",
                "cannot be undone: rm -rf",
            )
            .unwrap();
        runtime.deny_pending_approval(&id).expect("his answer");
        assert!(matches!(
            runtime.consent_outcome(&id),
            ConsentOutcome::Refused(_)
        ));
    }

    #[test]
    fn an_unknown_request_refuses_rather_than_polling_forever() {
        // The waiting loop treats `Refused` as terminal. If a forgotten id read
        // as `Pending` instead, the gateway thread would spin out its whole
        // timeout on a record that will never resolve.
        let runtime = EeveeRuntime::start();
        assert!(matches!(
            runtime.consent_outcome("approval-does-not-exist"),
            ConsentOutcome::Refused(_)
        ));
    }

    #[test]
    fn a_consent_request_without_a_reason_is_refused_before_it_reaches_him() {
        let mut runtime = EeveeRuntime::start();
        assert!(runtime.request_owner_consent("cap", "scope", "  ").is_err());
        assert!(
            runtime
                .request_owner_consent("cap", "scope", &"x".repeat(2_000))
                .is_err()
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shipped_company_roster_for_tests() -> Vec<roster::Persona> {
        let company_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../apps/desktop/ui/src/company.json");
        let company: roster::Company = serde_json::from_str(
            &std::fs::read_to_string(&company_path).expect("the shipped company file exists"),
        )
        .expect("the shipped company file parses");
        roster::personas_from_company(&company)
    }

    fn safe_schedule_request(schedule_id: &str, run_at_unix_ms: u64) -> CreateScheduleRequest {
        let input = serde_json::json!({});
        let capability = "runtime__inspect";
        let exact_scope = "runtime:read";
        CreateScheduleRequest {
            id: eevee_actions::ScheduleId::new(schedule_id).unwrap(),
            owner_id: "owner-1".into(),
            goal_id: eevee_actions::GoalId::new(format!("goal-{schedule_id}")).unwrap(),
            title: "Inspect runtime health".into(),
            action: eevee_actions::RegisteredScheduledAction {
                tool_id: "eevee.runtime.inspect".into(),
                tool_version: "1.0.0".into(),
                capability: capability.into(),
                exact_scope: exact_scope.into(),
                action_digest: scheduled_action_digest(capability, exact_scope, &input),
                input,
                consequence: eevee_actions::ScheduledActionConsequence::ReadOnly,
                risk: eevee_actions::ToolRisk::ReadOnly,
                approval_requirement: eevee_actions::ApprovalRequirement::Never,
                interruption_policy: eevee_actions::InterruptionPolicy::ResumeAutomatically,
            },
            timing: eevee_actions::ScheduleTiming::OneShot { run_at_unix_ms },
            timezone: "UTC".into(),
            enabled: true,
            misfire_policy: eevee_actions::ScheduleMisfirePolicy::RunOnce,
            misfire_grace_ms: 1_000,
            max_execution_lateness_ms: 60_000,
            retry_policy: eevee_actions::ScheduleRetryPolicy {
                max_attempts: 2,
                backoff_ms: 10,
                requires_material_change: true,
                retryable_failure_codes: vec!["process_interrupted".into()],
            },
        }
    }

    struct FakePlanner;

    impl PlannerProvider for FakePlanner {
        fn plan(&self, request: PlannerRequest) -> Result<PlannerResponse, String> {
            Ok(PlannerResponse {
                provider: "fake".to_string(),
                decision: PlannerDecision::AdvisoryResponse {
                    message: format!("advisory: {}", request.prompt),
                },
            })
        }
    }

    #[test]
    fn runtime_owns_mission_control_state() {
        let mut runtime = EeveeRuntime::start();
        runtime.request_privileged_demo_task();

        let snapshot = runtime.connect_mission_control();

        assert_eq!(snapshot.runtime_status, "ready");
        assert_eq!(snapshot.kernel_status, "ready");
        assert_eq!(snapshot.event_system_status, "ready");
        assert_eq!(snapshot.active_tasks.len(), 1);
        assert_eq!(snapshot.pending_approvals.len(), 1);
        assert_eq!(snapshot.session_reports.len(), 1);
    }

    #[test]
    fn milestone_demonstrates_all_event_classes() {
        let mut runtime = EeveeRuntime::start();
        runtime.request_privileged_demo_task();
        let _snapshot = runtime.connect_mission_control();

        assert!(!runtime.events_by_class(EventClass::Domain).is_empty());
        assert!(!runtime.events_by_class(EventClass::Projection).is_empty());
        assert!(!runtime.events_by_class(EventClass::Audit).is_empty());
        assert!(!runtime.events_by_class(EventClass::Ephemeral).is_empty());
    }

    #[test]
    fn scheduler_restart_recovery_is_persisted_and_redacted_in_snapshot() {
        let now = now_unix_ms();
        let mut runtime = EeveeRuntime::start();
        runtime
            .create_schedule_at(safe_schedule_request("runtime-restart", now), now - 1)
            .unwrap();
        let job_id = runtime.tick_scheduling_at(now).unwrap().created_job_ids[0].clone();
        runtime
            .claim_scheduled_job_at(&job_id, None, "initial-read", now)
            .unwrap();
        assert_eq!(
            runtime.scheduling_service().job(&job_id).unwrap().status,
            eevee_actions::ScheduledJobStatus::Running
        );

        let persisted = runtime.persisted_state();
        let restored = EeveeRuntime::start_with_persisted_state(Some(persisted));
        let recovered = restored.scheduling_service().job(&job_id).unwrap();
        assert_eq!(recovered.status, eevee_actions::ScheduledJobStatus::Queued);
        assert_eq!(
            recovered.attempts[0].status,
            eevee_actions::ScheduleAttemptStatus::Interrupted
        );

        let snapshot = restored.snapshot();
        assert_eq!(snapshot.scheduling.schedules.len(), 1);
        assert_eq!(snapshot.scheduling.jobs.len(), 1);
        assert_eq!(snapshot.scheduling.jobs[0].job_id, job_id);
        assert_eq!(
            snapshot.scheduling.jobs[0].status,
            eevee_actions::ScheduledJobStatus::Queued
        );
        let snapshot_json = serde_json::to_string(&snapshot.scheduling).unwrap();
        assert!(!snapshot_json.contains("typed_input"));
        assert!(!snapshot_json.contains("action_digest"));
        assert!(!snapshot_json.contains("exact_scope"));
        assert!(
            restored
                .events_by_class(EventClass::Audit)
                .iter()
                .any(|event| matches!(
                    event.payload,
                    EventPayload::Audit(AuditEvent::ScheduleRecoveryDecision { .. })
                ))
        );
    }

    #[test]
    fn agent_runtime_execution_audit_is_sanitized_and_correlated() {
        use eevee_actions::AgentTaskStatus;

        let mut runtime = EeveeRuntime::start();
        runtime.record_agent_runtime_execution_started(
            "task-connectivity",
            "eevee-connectivity",
            CorrelationId::new("corr-connectivity"),
        );
        let running = runtime.snapshot();
        assert_eq!(
            running.application_state.state,
            EeveeApplicationState::Monitoring
        );
        assert_eq!(
            running.latest_event_summary,
            "Eevee is verifying Hermes connectivity"
        );
        assert_eq!(
            running.active_tasks,
            vec![ActiveTask {
                id: "task-connectivity".into(),
                title: "Eevee — Hermes connectivity".into(),
                status: TaskStatus::Running,
                current_step: "Eevee is verifying Hermes connectivity".into(),
            }]
        );

        runtime.record_agent_runtime_execution_finished(
            "task-connectivity",
            "eevee-connectivity",
            AgentTaskStatus::Completed,
            Some(0),
            CorrelationId::new("corr-connectivity"),
        );
        let completed = runtime.snapshot();
        assert_eq!(
            completed.application_state.state,
            EeveeApplicationState::Idle
        );
        assert_eq!(
            completed.latest_event_summary,
            "Eevee completed Hermes connectivity verification"
        );
        assert_eq!(completed.active_tasks[0].status, TaskStatus::Completed);
        assert_eq!(
            completed.active_tasks[0].current_step,
            "Eevee completed Hermes connectivity verification"
        );

        let audit_events = runtime
            .events_by_class(EventClass::Audit)
            .into_iter()
            .filter(|event| {
                matches!(
                    event.payload,
                    EventPayload::Audit(AuditEvent::AgentRuntimeExecutionStarted { .. })
                        | EventPayload::Audit(AuditEvent::AgentRuntimeExecutionFinished { .. })
                )
            })
            .collect::<Vec<_>>();
        assert_eq!(audit_events.len(), 2);

        let EventPayload::Audit(AuditEvent::AgentRuntimeExecutionStarted { task_id, agent_id }) =
            &audit_events[0].payload
        else {
            panic!("expected execution-started audit event");
        };
        assert_eq!(task_id, "task-connectivity");
        assert_eq!(agent_id, "eevee-connectivity");

        let EventPayload::Audit(AuditEvent::AgentRuntimeExecutionFinished {
            task_id,
            agent_id,
            status,
            exit_code,
        }) = &audit_events[1].payload
        else {
            panic!("expected execution-finished audit event");
        };
        assert_eq!(task_id, "task-connectivity");
        assert_eq!(agent_id, "eevee-connectivity");
        assert_eq!(status, "completed");
        assert_eq!(*exit_code, Some(0));

        for event in audit_events {
            assert_eq!(event.metadata.actor, "runtime");
            assert_eq!(event.metadata.source, "agent:eevee-connectivity");
            assert_eq!(event.metadata.correlation_id.as_str(), "corr-connectivity");
            let rendered = format!("{event:?}").to_ascii_lowercase();
            for forbidden in [
                "objective",
                "command_line",
                "stdout",
                "stderr",
                "provider",
                "model",
                "workspace",
                "secret",
            ] {
                assert!(
                    !rendered.contains(forbidden),
                    "audit event exposed forbidden field {forbidden}"
                );
            }
        }
    }

    #[test]
    fn project_health_resource_reveal_audit_is_sanitized() {
        let mut runtime = EeveeRuntime::start();
        runtime.record_project_health_resource_reveal_attempt(
            "../../private/path",
            "unexpected-outcome",
            true,
            "Finder error at /Users/connorrivera/Developer/Eevee/artifacts/project-health/latest.json",
        );

        let event = runtime
            .events_by_class(EventClass::Audit)
            .into_iter()
            .rev()
            .find(|event| {
                matches!(
                    event.payload,
                    EventPayload::Audit(AuditEvent::ProjectHealthResourceRevealAttempted { .. })
                )
            })
            .expect("project health reveal audit event");
        let EventPayload::Audit(AuditEvent::ProjectHealthResourceRevealAttempted {
            resource_id,
            outcome,
            exact_selection_verified,
            detail,
        }) = &event.payload
        else {
            panic!("expected project health reveal event");
        };
        assert_eq!(resource_id, "rejected-resource-id");
        assert_eq!(outcome, "failed");
        assert!(!*exact_selection_verified);
        assert_eq!(detail, "Finder reveal attempt failed.");
        assert!(!detail.contains("/Users/connorrivera"));
        assert_eq!(event.metadata.source, "eevee-project-briefing");
    }

    #[test]
    fn agent_runtime_execution_does_not_verify_if_any_worker_failed() {
        use eevee_actions::AgentTaskStatus;

        let workers = [
            (
                "task-scout",
                "eevee-clip-scout",
                "Scout — clip sourcing",
                "Scout is sourcing and validating recent clips",
            ),
            (
                "task-remy",
                "eevee-video-editor",
                "Remy — video editing and staging",
                "Remy is editing and staging the private draft",
            ),
            (
                "task-ada",
                "eevee-channel-analyst",
                "Ada — channel analytics",
                "Ada is refreshing channel analytics",
            ),
        ];
        let mut runtime = EeveeRuntime::start();

        for (task_id, agent_id, _, _) in workers {
            runtime.record_agent_runtime_execution_started(
                task_id,
                agent_id,
                CorrelationId::new(format!("corr-{task_id}")),
            );
        }

        let running = runtime.snapshot();
        assert_eq!(
            running.application_state.state,
            EeveeApplicationState::Monitoring
        );
        assert_eq!(running.active_tasks.len(), workers.len());
        for (task_id, _, title, current_step) in workers {
            let task = running
                .active_tasks
                .iter()
                .find(|task| task.id == task_id)
                .expect("known Eevee worker should be projected");
            assert_eq!(task.title, title);
            assert_eq!(task.status, TaskStatus::Running);
            assert_eq!(task.current_step, current_step);
        }

        runtime.record_agent_runtime_execution_finished(
            "task-scout",
            "eevee-clip-scout",
            AgentTaskStatus::Failed,
            Some(1),
            CorrelationId::new("corr-task-scout"),
        );
        let scout_finished = runtime.snapshot();
        assert_eq!(
            scout_finished.application_state.state,
            EeveeApplicationState::Monitoring
        );
        let scout = scout_finished
            .active_tasks
            .iter()
            .find(|task| task.id == "task-scout")
            .expect("Scout should remain visible after finishing");
        assert_eq!(scout.status, TaskStatus::Blocked);
        assert_eq!(
            scout.current_step,
            "Scout failed during clip sourcing and validation"
        );

        runtime.record_agent_runtime_execution_finished(
            "task-remy",
            "eevee-video-editor",
            AgentTaskStatus::Completed,
            Some(0),
            CorrelationId::new("corr-task-remy"),
        );
        assert_eq!(
            runtime.snapshot().application_state.state,
            EeveeApplicationState::Monitoring
        );

        runtime.record_agent_runtime_execution_finished(
            "task-ada",
            "eevee-channel-analyst",
            AgentTaskStatus::Completed,
            Some(0),
            CorrelationId::new("corr-task-ada"),
        );
        let finished = runtime.snapshot();
        assert_eq!(
            finished.application_state.state,
            EeveeApplicationState::Error
        );
        assert_eq!(
            finished.application_state.reason,
            "one or more external worker runtime executions did not complete successfully"
        );
        let ada = finished
            .active_tasks
            .iter()
            .find(|task| task.id == "task-ada")
            .expect("Ada should remain visible after finishing");
        assert_eq!(ada.status, TaskStatus::Completed);
        assert_eq!(ada.current_step, "Ada completed channel analytics");
        assert_eq!(
            finished.latest_event_summary,
            "Ada completed channel analytics"
        );
        assert_eq!(runtime.session_manager.current_session.tasks_completed, 2);
    }

    #[test]
    fn prior_runtime_failure_prevents_later_success_from_emitting_work_verified() {
        use eevee_actions::AgentTaskStatus;

        let mut runtime = EeveeRuntime::start();
        runtime.record_agent_runtime_execution_started(
            "task-scout-failed",
            "eevee-clip-scout",
            CorrelationId::new("corr-scout-failed"),
        );
        runtime.record_agent_runtime_execution_finished(
            "task-scout-failed",
            "eevee-clip-scout",
            AgentTaskStatus::Failed,
            Some(1),
            CorrelationId::new("corr-scout-failed"),
        );
        assert_eq!(runtime.session_manager.current_session.tasks_completed, 0);
        runtime
            .transition_application_state(
                EeveeStateEvent::Recovered,
                "failure acknowledged for regression test",
            )
            .unwrap();

        runtime.record_agent_runtime_execution_started(
            "task-connectivity-after-failure",
            "eevee-connectivity",
            CorrelationId::new("corr-connectivity-after-failure"),
        );
        runtime.record_agent_runtime_execution_finished(
            "task-connectivity-after-failure",
            "eevee-connectivity",
            AgentTaskStatus::Completed,
            Some(0),
            CorrelationId::new("corr-connectivity-after-failure"),
        );

        let snapshot = runtime.snapshot();
        assert_eq!(
            snapshot.application_state.state,
            EeveeApplicationState::Error
        );
        assert_eq!(
            snapshot.application_state.reason,
            "one or more external worker runtime executions did not complete successfully"
        );
        assert_eq!(runtime.session_manager.current_session.tasks_completed, 1);
    }

    #[test]
    fn agent_runtime_execution_does_not_project_unknown_or_unsafe_identifiers() {
        let mut runtime = EeveeRuntime::start();

        runtime.record_agent_runtime_execution_started(
            "task-unknown",
            "unregistered-worker",
            CorrelationId::new("corr-unknown"),
        );
        runtime.record_agent_runtime_execution_started(
            "task\nunsafe",
            "eevee-clip-scout",
            CorrelationId::new("corr-unsafe"),
        );

        let snapshot = runtime.snapshot();
        assert!(snapshot.active_tasks.is_empty());
        assert_eq!(
            snapshot.application_state.state,
            EeveeApplicationState::Idle
        );
    }

    #[test]
    fn conversation_context_is_structured_and_includes_retained_dialogue() {
        let mut runtime = EeveeRuntime::start();
        for turn in 0..12 {
            runtime.record_conversation_exchange(
                format!("follow-up question {turn}"),
                format!("contextual answer {turn}"),
                ConversationEntryType::AdvisoryResponse,
            );
        }

        let context = runtime.conversation_context_for("What is running?");

        assert_eq!(context.schema_version, 1);
        assert!(context.captured_at.unix_ms > 0);
        assert!(!context.captured_at.local_rfc3339.is_empty());
        assert_eq!(context.intent, Some(ConversationIntent::StatusRequest));
        assert!(context.conversation_history.len() > 16);
        assert!(
            context
                .conversation_history
                .iter()
                .any(|entry| entry.role == ConversationRole::User
                    && entry.content == "follow-up question 0")
        );
        assert!(
            context
                .conversation_history
                .iter()
                .any(|entry| entry.role == ConversationRole::Assistant
                    && entry.content == "contextual answer 11")
        );
        assert!(context.pending_approvals.is_empty());
        assert!(context.current_incidents.is_empty());
    }

    #[test]
    fn an_assistant_notice_lands_in_the_log_and_her_history_without_a_user_turn() {
        // The live-update primitive: a deputy finishing while he is typing
        // posts one Eevee-only line. It must render (agent_result is not on
        // the transcript deny-list), it must NOT invent a user turn, and it
        // must reach her own history as an assistant line so she does not
        // deliver the same report a second time on his next message.
        let mut runtime = EeveeRuntime::start();
        let before_users = runtime
            .conversation_log()
            .iter()
            .filter(|entry| entry.entry_type == ConversationEntryType::User)
            .count();

        runtime.record_assistant_notice("Done — check the RankForge slot: it is staged.");

        let entry = runtime.conversation_log().last().expect("an entry");
        assert_eq!(entry.speaker, "Eevee");
        assert_eq!(entry.entry_type, ConversationEntryType::AgentResult);
        assert!(entry.message.contains("RankForge slot"));
        let after_users = runtime
            .conversation_log()
            .iter()
            .filter(|entry| entry.entry_type == ConversationEntryType::User)
            .count();
        assert_eq!(before_users, after_users, "no user turn was fabricated");

        let context = runtime.conversation_context_for("morning");
        assert!(
            context
                .conversation_history
                .iter()
                .any(|entry| entry.role == ConversationRole::Assistant
                    && entry.content.contains("RankForge slot")),
            "the notice is part of what she remembers saying"
        );
    }

    /// Place an exchange inside a resolved window, at noon on its first day.
    fn archived_at(window: &TimeWindow, owner: &str, eevee: &str) -> ArchivedExchange {
        ArchivedExchange {
            id: format!("exchange-{owner}"),
            occurred_at_unix_ms: window.start_unix_ms + 12 * 3_600_000,
            owner_said: owner.into(),
            eevee_said: Some(eevee.into()),
            responded_at_unix_ms: None,
        }
    }

    #[test]
    fn the_archive_keeps_far_more_than_the_replayed_window() {
        // The forty-entry cap bounds replay. It must not bound what is kept:
        // sixty exchanges is one long evening, and losing the first forty of
        // them is the whole complaint.
        let mut runtime = EeveeRuntime::start();
        for turn in 0..60 {
            runtime.record_conversation_exchange(
                format!("question {turn}"),
                format!("answer {turn}"),
                ConversationEntryType::AdvisoryResponse,
            );
        }

        assert_eq!(
            runtime.conversation_log.len(),
            REPLAYED_CONVERSATION_ENTRIES
        );
        assert_eq!(runtime.conversation_archive().len(), 60);
        assert_eq!(
            runtime.conversation_archive().exchanges()[0].owner_said,
            "question 0"
        );
        assert_eq!(
            runtime.conversation_archive().exchanges()[0]
                .eevee_said
                .as_deref(),
            Some("answer 0")
        );

        // And the projection into the packet stays exactly as bounded as it was.
        let context = runtime.conversation_context_for("what is running?");
        assert_eq!(
            context.conversation_history.len(),
            REPLAYED_CONVERSATION_ENTRIES
        );
    }

    #[test]
    fn recall_reaches_past_the_replayed_window_and_quotes_him_verbatim() {
        let mut runtime = EeveeRuntime::start();
        let last_tuesday = runtime
            .resolve_conversation_time_window("last Tuesday")
            .expect("last Tuesday resolves");
        runtime.restore_conversation_archive(vec![
            archived_at(
                &last_tuesday,
                "the greenhouse glazing order slipped again",
                "I will chase the supplier.",
            ),
            archived_at(&last_tuesday, "and the skylight still leaks", "Noted."),
        ]);
        // Bury it under a full replay window of unrelated dialogue.
        for turn in 0..60 {
            runtime.record_conversation_exchange(
                format!("unrelated question {turn}"),
                format!("unrelated answer {turn}"),
                ConversationEntryType::AdvisoryResponse,
            );
        }

        let context =
            runtime.conversation_context_for("what did I say about the glazing last Tuesday?");
        let recall = context
            .conversation_recall
            .clone()
            .expect("a dated recall question must reach the archive");

        assert_eq!(recall.cue, RecallCue::ExplicitRecall);
        assert_eq!(recall.window.unwrap().label, last_tuesday.label);
        assert!(!recall.found_nothing);
        assert_eq!(recall.exchanges.len(), 1);
        let recalled = &recall.exchanges[0];
        // Verbatim, and dated with the real moment rather than a paraphrase.
        assert_eq!(
            recalled.owner_said,
            "the greenhouse glazing order slipped again"
        );
        assert_eq!(
            recalled.eevee_said.as_deref(),
            Some("I will chase the supplier.")
        );
        assert_eq!(recalled.matched_terms, vec!["glazing"]);
        assert!(recalled.occurred_at_local.contains("Tuesday"));
        assert!(last_tuesday.contains(recalled.occurred_at_unix_ms));

        // The packet crosses to the transport as JSON, and the surface strips
        // `conversation_history` by name. This has to survive that as its own
        // labelled field rather than as more transcript.
        let wire = serde_json::to_value(&context).unwrap();
        assert!(wire.get("conversation_recall").is_some());
        let quoted = wire["conversation_recall"]["exchanges"][0]["owner_said"]
            .as_str()
            .unwrap();
        assert_eq!(quoted, "the greenhouse glazing order slipped again");
    }

    #[test]
    fn an_ordinary_turn_carries_no_recall_at_all() {
        let mut runtime = EeveeRuntime::start();
        for turn in 0..8 {
            runtime.record_conversation_exchange(
                format!("the greenhouse glazing note {turn}"),
                "Noted.".to_string(),
                ConversationEntryType::AdvisoryResponse,
            );
        }

        for utterance in [
            "what's up",
            "open the greenhouse plans",
            "remind me to call the supplier",
            "",
        ] {
            let context = runtime.conversation_context_for(utterance);
            assert!(
                context.conversation_recall.is_none(),
                "{utterance:?} must not drag old exchanges into the packet"
            );
            // Absent from the wire entirely, not present and empty: an empty
            // block still costs the model attention it should spend elsewhere.
            let wire = serde_json::to_value(&context).unwrap();
            assert!(wire.get("conversation_recall").is_none(), "{utterance:?}");
        }
    }

    #[test]
    fn recall_reports_finding_nothing_instead_of_going_quiet() {
        // Silence is indistinguishable from "I never searched", and an empty
        // recall block is exactly where a plausible past gets invented.
        let runtime = EeveeRuntime::start();
        let recall = runtime
            .conversation_context_for("what did I say about the glazing last Tuesday?")
            .conversation_recall
            .expect("the question reached backwards, so the answer is on record");

        assert!(recall.found_nothing);
        assert!(recall.exchanges.is_empty());
    }

    #[test]
    fn what_reaches_the_prompt_is_bounded_in_count_and_in_length() {
        let mut runtime = EeveeRuntime::start();
        let last_tuesday = runtime
            .resolve_conversation_time_window("last Tuesday")
            .expect("last Tuesday resolves");
        let sprawling = "glazing ".repeat(600);
        let archived = (0..20)
            .map(|index| ArchivedExchange {
                id: format!("exchange-{index}"),
                occurred_at_unix_ms: last_tuesday.start_unix_ms + index * 60_000,
                owner_said: sprawling.clone(),
                eevee_said: Some(sprawling.clone()),
                responded_at_unix_ms: None,
            })
            .collect::<Vec<_>>();
        runtime.restore_conversation_archive(archived);

        let recall = runtime
            .conversation_context_for("what did I say about the glazing last Tuesday?")
            .conversation_recall
            .expect("recall fires");

        assert_eq!(recall.exchanges.len(), MAX_RECALLED_EXCHANGES);
        for recalled in &recall.exchanges {
            // The stored text is far longer; the prompt gets the bounded form.
            assert!(recalled.owner_said.chars().count() <= RECALLED_TEXT_LIMIT + 1);
            assert!(
                recalled
                    .eevee_said
                    .as_ref()
                    .is_none_or(|reply| reply.chars().count() <= RECALLED_TEXT_LIMIT + 1)
            );
        }
    }

    #[test]
    fn the_owners_memory_switch_governs_both_capture_and_recall() {
        let mut runtime = EeveeRuntime::start();
        let revision = runtime.snapshot_revision;
        let mut settings = runtime.owner_memory_settings().clone();
        settings.memory_enabled = false;
        runtime
            .update_owner_memory_settings(settings, revision)
            .unwrap();

        runtime.record_conversation_exchange(
            "the greenhouse glazing slipped",
            "Noted.",
            ConversationEntryType::AdvisoryResponse,
        );
        assert!(runtime.conversation_archive().is_empty());
        assert!(
            runtime
                .conversation_context_for("what did I say about the glazing yesterday?")
                .conversation_recall
                .is_none()
        );
    }

    #[test]
    fn a_turn_is_written_half_by_half_and_reads_back_as_the_whole_exchange() {
        // The two halves of a turn no longer happen at the same time: his line
        // is written when he sends it and hers when she lands it, which is the
        // whole of "when I text her, it takes forever to show up on the UI".
        // What must not change is the result — the pair still has to read back
        // exactly as `record_conversation_exchange` leaves it, because the
        // model's history and the durable archive are both built from it.
        let mut split = EeveeRuntime::start();
        split.record_owner_utterance("what is the roof doing");
        // Between the two writes his line stands alone, which is the point.
        assert_eq!(
            split
                .snapshot()
                .conversation_log
                .iter()
                .map(|entry| (entry.speaker.clone(), entry.message.clone()))
                .collect::<Vec<_>>(),
            vec![("USER".to_string(), "what is the roof doing".to_string())],
        );
        split.record_assistant_reply("Holding.", ConversationEntryType::AdvisoryResponse);

        let mut paired = EeveeRuntime::start();
        paired.record_conversation_exchange(
            "what is the roof doing",
            "Holding.",
            ConversationEntryType::AdvisoryResponse,
        );

        let lines = |runtime: &mut EeveeRuntime| {
            runtime
                .snapshot()
                .conversation_log
                .iter()
                .map(|entry| {
                    (
                        entry.speaker.clone(),
                        entry.message.clone(),
                        entry.entry_type.clone(),
                    )
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(lines(&mut split), lines(&mut paired));
        assert_eq!(
            split.conversation_archive().len(),
            paired.conversation_archive().len(),
        );
        assert_eq!(
            split.conversation_context().conversation_history.len(),
            paired.conversation_context().conversation_history.len(),
        );
    }

    #[test]
    fn narration_is_read_in_the_transcript_and_kept_out_of_what_she_remembers() {
        // Everything she says now reaches the log, including the blocks she
        // writes on the way to an answer. That is a DISPLAY promise; it must
        // not quietly become a memory one. A turn with a dozen tool calls
        // produces a dozen of these, and letting them into the replay window
        // would push the actual conversation out of it — and answer "what did
        // we say about this" with her own footnotes.
        let mut runtime = EeveeRuntime::start();
        runtime.record_owner_utterance("why is nothing publishing");
        runtime.record_narration("Checking the pipeline before I say anything.");
        runtime.record_assistant_reply(
            "TikTok is refusing the uploads.",
            ConversationEntryType::AdvisoryResponse,
        );

        assert_eq!(
            runtime
                .snapshot()
                .conversation_log
                .iter()
                .map(|entry| entry.message.as_str())
                .collect::<Vec<_>>(),
            vec![
                "why is nothing publishing",
                "Checking the pipeline before I say anything.",
                "TikTok is refusing the uploads.",
            ],
        );
        assert_eq!(
            runtime
                .conversation_context()
                .conversation_history
                .iter()
                .map(|turn| turn.content.as_str())
                .collect::<Vec<_>>(),
            vec![
                "why is nothing publishing",
                "TikTok is refusing the uploads."
            ],
        );
        // Nor into the 180-day archive, for the same reason: one exchange
        // went in — his question and her answer — and the narration between
        // them added nothing to it.
        assert_eq!(runtime.conversation_archive().len(), 1);
    }

    #[test]
    fn clearing_local_history_erases_the_archive_and_tells_storage_to_delete() {
        let mut runtime = EeveeRuntime::start();
        runtime.record_conversation_exchange(
            "something private",
            "Noted.",
            ConversationEntryType::AdvisoryResponse,
        );
        assert_eq!(runtime.conversation_archive().len(), 1);

        runtime.clear_local_runtime_history();
        assert!(runtime.conversation_archive().is_empty());
        assert!(matches!(
            runtime.take_conversation_archive_write(),
            Some(ConversationArchiveWrite::Replace(remaining)) if remaining.is_empty()
        ));
    }

    #[test]
    fn conversation_context_recalls_only_confirmed_or_active_runtime_safe_memory() {
        let mut runtime = EeveeRuntime::start();
        runtime
            .remember(RememberInput {
                category: MemoryCategory::Operational,
                subject: "unverified runtime guess".into(),
                project: None,
                source: "runtime".into(),
                content: "Never expose this observed guess".into(),
                structured_payload: serde_json::json!({}),
                confidence: Some(900),
                verification_status: Some(MemoryVerification::Pending),
                related_job_id: None,
                related_incident_id: None,
                outcome: None,
                expires_at_unix_ms: None,
                stale_after_unix_ms: None,
            })
            .unwrap();
        runtime
            .remember_preference(
                "answer style".into(),
                None,
                "Use direct answers".into(),
                "owner".into(),
            )
            .unwrap();

        let context = runtime.conversation_context_for("How should you answer?");
        assert!(context.recent_memories.is_empty());
        assert_eq!(context.user_preferences.len(), 1);
        assert_eq!(context.user_preferences[0].value, "Use direct answers");
        let serialized = serde_json::to_string(&context).unwrap();
        assert!(!serialized.contains("Never expose this observed guess"));
    }

    #[test]
    fn focused_and_highlighted_ui_state_reaches_the_next_conversation_turn() {
        use crate::domains::{SurfaceActionKind, SurfaceCommand};

        let mut runtime = EeveeRuntime::start();
        runtime.ensure_builtin_domain_assets(1).unwrap();
        runtime
            .handle_surface_command(SurfaceCommand {
                command_id: "focus-code-diff".into(),
                surface_id: "surface.code_diff".into(),
                action: SurfaceActionKind::Focus,
                object_ids: Vec::new(),
                payload: serde_json::json!({}),
                issued_at_unix_ms: 2,
            })
            .unwrap();
        runtime
            .handle_surface_command(SurfaceCommand {
                command_id: "update-code-selection".into(),
                surface_id: "surface.code_diff".into(),
                action: SurfaceActionKind::Update,
                object_ids: Vec::new(),
                payload: serde_json::json!({
                    "kind": "code_selection",
                    "start_line": 12,
                    "end_line": 14,
                    "excerpt": "if blocked { continue_work(); }"
                }),
                issued_at_unix_ms: 3,
            })
            .unwrap();
        runtime
            .handle_surface_command(SurfaceCommand {
                command_id: "highlight-code-selection".into(),
                surface_id: "surface.code_diff".into(),
                action: SurfaceActionKind::Highlight,
                object_ids: vec!["diff-lines-12-14".into()],
                payload: serde_json::json!({}),
                issued_at_unix_ms: 4,
            })
            .unwrap();

        let context = runtime.conversation_context_for("Would this fix it?");
        let surface = context.ui_context.first().expect("focused surface context");
        assert_eq!(surface.surface_id, "surface.code_diff");
        assert!(surface.focused);
        assert_eq!(surface.highlighted_object_ids, ["diff-lines-12-14"]);
        assert!(
            surface
                .state_summary
                .as_deref()
                .is_some_and(|summary| summary.contains("continue_work"))
        );
    }

    #[test]
    fn legacy_worker_state_is_never_exposed_to_conversation() {
        let mut runtime = EeveeRuntime::start();
        runtime.configure_supervised_agents([("production".into(), "Luna".into())]);
        runtime.configure_agent_identities([AgentIdentity {
            technical_id: "production".into(),
            display_name: "Luna".into(),
            role: "Production Agent".into(),
            responsibility: "Uses approved existing assets and never generates visuals".into(),
            personality_descriptor: None,
        }]);

        let context = runtime.conversation_context_for("What can you help me with?");
        assert!(context.agent_states.is_empty());
    }

    #[test]
    fn retired_worker_reset_preserves_eevee_identity() {
        let mut runtime = EeveeRuntime::start();

        runtime.remove_all_background_worker_state();

        assert_eq!(runtime.snapshot().latest_event_summary, "Eevee is ready");
    }

    #[test]
    fn retired_worker_reset_recovers_a_stale_failure_projection() {
        let mut runtime = EeveeRuntime::start();
        runtime
            .transition_application_state(
                EeveeStateEvent::FailureRaised,
                "transient prior-session failure",
            )
            .unwrap();

        runtime.remove_all_background_worker_state();

        assert_eq!(
            runtime.snapshot().application_state.state,
            EeveeApplicationState::Idle
        );
        assert_eq!(runtime.snapshot().latest_event_summary, "Eevee is ready");
    }

    #[test]
    fn conversation_request_assembles_authoritative_facts_without_worker_dialogue() {
        let mut runtime = EeveeRuntime::start();
        runtime.configure_supervised_agents([
            ("operations".into(), "Emma".into()),
            ("production".into(), "Luna".into()),
            ("publisher".into(), "Sarah".into()),
            ("engineer".into(), "Tom".into()),
        ]);
        runtime.projects.push(eevee_actions::ProjectRecord {
            id: "project-eevee".into(),
            name: "Eevee".into(),
            status: "active".into(),
            owner_agent: "operations".into(),
            summary: "Desktop Chief of Staff".into(),
            updated_at_unix_ms: u128::from(now_unix_ms()),
        });
        runtime
            .set_current_project(Some("project-eevee".into()))
            .unwrap();
        runtime
            .remember_preference(
                "response density".into(),
                Some("Eevee".into()),
                "Keep routine answers concise".into(),
                "owner".into(),
            )
            .unwrap();
        runtime
            .remember(RememberInput {
                category: MemoryCategory::Operational,
                subject: "agent reporting".into(),
                project: Some("Eevee".into()),
                source: "test".into(),
                content: "Agent status must include independent verification evidence".into(),
                structured_payload: serde_json::json!({}),
                confidence: Some(900),
                verification_status: Some(MemoryVerification::Verified),
                related_job_id: None,
                related_incident_id: None,
                outcome: Some(MemoryOutcome::Success),
                expires_at_unix_ms: None,
                stale_after_unix_ms: None,
            })
            .unwrap();

        let now = now_unix_ms();
        runtime
            .supervision
            .register_job(
                "job-active",
                "operations",
                "Emma",
                "Coordinate the active queue",
                "corr-active",
                now,
            )
            .unwrap();
        runtime
            .supervision
            .transition("job-active", JobStatus::Starting, "Accepted", now)
            .unwrap();
        runtime
            .supervision
            .transition("job-active", JobStatus::Running, "Reading queue", now)
            .unwrap();
        runtime
            .supervision
            .heartbeat("job-active", now + 1)
            .unwrap();
        runtime
            .supervision
            .progress("job-active", Some(42), "Validating handoffs", now + 2)
            .unwrap();

        runtime
            .supervision
            .register_job(
                "job-verified",
                "production",
                "Luna",
                "Create an approved asset",
                "corr-verified",
                now,
            )
            .unwrap();
        runtime
            .supervision
            .transition("job-verified", JobStatus::Starting, "Accepted", now)
            .unwrap();
        runtime
            .supervision
            .transition("job-verified", JobStatus::Running, "Rendering", now)
            .unwrap();
        runtime
            .supervision
            .evidence("job-verified", "artifact_receipt:asset", now);
        runtime
            .supervision
            .complete_and_verify("job-verified", "Artifact rendered", now)
            .unwrap();

        runtime
            .supervision
            .register_job(
                "job-failed",
                "engineer",
                "Tom",
                "Check the integration",
                "corr-failed",
                now,
            )
            .unwrap();
        runtime
            .supervision
            .fail(
                "job-failed",
                "integration_failure",
                "Health check failed",
                IncidentSeverity::Warning,
                now,
            )
            .unwrap();
        runtime
            .supervision
            .recover(
                "job-failed",
                RecoveryAction::RetryJob,
                "The controlled retry also failed",
                false,
                None,
                now + 1,
            )
            .unwrap();
        runtime.request_agent_capability(
            "agent:publisher",
            "buffer__publish",
            "channel:approved",
            "Publishing needs owner approval",
            CorrelationId::new("approval-context"),
        );
        runtime.conversation_log.push(ConversationEntry {
            id: "conversation-agent-transcript".into(),
            speaker: "Luna".into(),
            message: "This worker transcript must not reach the model".into(),
            entry_type: ConversationEntryType::AgentTranscript,
        });
        runtime.record_conversation_exchange(
            "How are the agents?",
            "Model-authored status response",
            ConversationEntryType::AdvisoryResponse,
        );
        runtime.record_agent_result("Eevee-authored verified result".into());

        let request = runtime.conversation_request("What is running?");
        assert_eq!(request.intent, ConversationIntent::StatusRequest);
        assert!(request.context.agent_states.is_empty());
        assert_eq!(
            request.context.current_project.as_ref().unwrap().id,
            "project-eevee"
        );
        assert!(request.context.active_task.is_none());
        assert_eq!(request.context.pending_approvals.len(), 1);
        assert!(request.context.current_incidents.is_empty());
        assert!(request.context.todays_accomplishments.is_empty());
        assert!(request.context.recent_memories.len() <= 8);
        assert_eq!(request.context.user_preferences.len(), 1);
        assert!(request.personality.traits.contains(&"calm".into()));
        assert!(
            request
                .context
                .conversation_history
                .iter()
                .all(|turn| !turn.content.contains("worker transcript"))
        );
        assert!(request.context.conversation_history.iter().any(|turn| {
            turn.role == ConversationRole::Assistant
                && turn.content == "Eevee-authored verified result"
        }));
    }

    #[test]
    fn test_runtime_event_flows_through_kernel_and_event_system() {
        let mut runtime = EeveeRuntime::start();
        runtime.emit_test_runtime_event();

        let snapshot = runtime.snapshot();

        assert_eq!(snapshot.active_tasks.len(), 1);
        assert_eq!(snapshot.active_tasks[0].status, TaskStatus::Completed);
        assert!(snapshot.latest_event_summary.contains("Test runtime event"));
        assert!(
            runtime
                .events_by_class(EventClass::Audit)
                .iter()
                .any(|event| matches!(
                    event.payload,
                    EventPayload::Audit(AuditEvent::RuntimeTestEventAuthorized { .. })
                ))
        );
        assert!(
            runtime
                .events_by_class(EventClass::Projection)
                .iter()
                .any(|event| matches!(
                    event.payload,
                    EventPayload::Projection(ProjectionEvent::MissionControlUpdated)
                ))
        );
    }

    #[test]
    fn local_command_creates_runtime_backed_task() {
        let mut runtime = EeveeRuntime::start();
        runtime.submit_local_command("create test task");

        let snapshot = runtime.snapshot();

        assert_eq!(snapshot.active_tasks.len(), 1);
        assert_eq!(snapshot.active_tasks[0].status, TaskStatus::Completed);
        assert!(
            snapshot
                .latest_event_summary
                .contains("Created and completed")
        );
        assert_eq!(snapshot.recent_activity[0].title, "Task created");
    }

    #[test]
    fn local_command_requests_and_approves_kernel_approval() {
        let mut runtime = EeveeRuntime::start();
        runtime.submit_local_command("request approval");

        let snapshot = runtime.snapshot();
        let approval_id = snapshot.pending_approvals[0].id.clone();

        runtime.approve_pending_approval(&approval_id).unwrap();
        let snapshot = runtime.snapshot();

        assert!(snapshot.pending_approvals.is_empty());
        assert_eq!(snapshot.active_tasks[0].status, TaskStatus::Completed);
        assert!(snapshot.latest_event_summary.contains("approved"));
    }

    #[test]
    fn local_command_can_deny_kernel_approval() {
        let mut runtime = EeveeRuntime::start();
        runtime.submit_local_command("request approval");

        let snapshot = runtime.snapshot();
        let approval_id = snapshot.pending_approvals[0].id.clone();

        runtime.deny_pending_approval(&approval_id).unwrap();
        let snapshot = runtime.snapshot();

        assert!(snapshot.pending_approvals.is_empty());
        assert_eq!(snapshot.active_tasks[0].status, TaskStatus::Blocked);
        assert!(snapshot.latest_event_summary.contains("denied"));
    }

    #[test]
    fn freeform_command_requires_planner_and_records_advisory_response() {
        let mut runtime = EeveeRuntime::start();
        let outcome = runtime.submit_local_command("what should I focus on?");
        let LocalCommandOutcome::PlannerRequired(request) = outcome else {
            panic!("freeform command should route to PlannerProvider");
        };

        let response = FakePlanner.plan(request.clone());
        runtime.record_planner_response(request, response);
        let snapshot = runtime.snapshot();

        assert!(snapshot.latest_event_summary.contains("Planner advisory"));
        assert!(
            snapshot
                .conversation_log
                .iter()
                .any(|entry| entry.message.contains("advisory"))
        );
    }

    #[test]
    fn runtime_restores_persisted_state_with_session_report() {
        let restored = PersistedRuntimeState {
            reminders: Default::default(),
            deputies: Default::default(),
            initiative: Default::default(),
            last_build: None,
            snapshot_revision: 41,
            supervision: Supervisor::default(),
            memory: MemoryService::default(),
            application_state: Some(EeveeApplicationState::Monitoring),
            owner_location: Some("Raleigh, North Carolina".into()),
            current_project_id: None,
            core_registry: core_registry::CoreRegistryState::default(),
            domain_state: eevee_domains::DomainState::default(),
            goal_execution: GoalExecutionService::default(),
            recommendations: RecommendationService::default(),
            analytics: AnalyticsService::default(),
            scheduling: SchedulingService::default(),
            agent_execution: AgentExecutionCoordinator::default(),
            conversation_log: vec![ConversationEntry {
                id: "conversation-7".to_string(),
                speaker: "USER".to_string(),
                message: "restore me".to_string(),
                entry_type: ConversationEntryType::User,
            }],
            recent_activity: vec![ActivityEntry {
                id: "activity-4".to_string(),
                title: "Prior work".to_string(),
                detail: "Loaded from local database".to_string(),
            }],
            task_history: vec![ActiveTask {
                id: "task-3".to_string(),
                title: "Prior task".to_string(),
                status: TaskStatus::Completed,
                current_step: "Persisted".to_string(),
            }],
            approval_history: vec![PendingApproval {
                id: "approval-2".to_string(),
                actor: "mission-control".to_string(),
                capability: "demo".to_string(),
                scope: "local".to_string(),
                reason: "restore test".to_string(),
                status: ApprovalStatus::Approved,
                binding: None,
                approving_party: Some("owner".into()),
                resolved_at_unix_ms: Some(1),
                revoked_at_unix_ms: None,
                execution_results: Vec::new(),
                audit_trail: Vec::new(),
            }],
            session_reports: vec![SessionReportSummary {
                id: "session-report-old".to_string(),
                title: "Old report".to_string(),
                status: "prior".to_string(),
            }],
            sessions: vec![RuntimeSession {
                session_id: "session-1000".to_string(),
                started_at_unix_ms: 1000,
                ended_at_unix_ms: Some(61_000),
                duration_ms: Some(60_000),
                tasks_created: 2,
                tasks_completed: 1,
                approvals_requested: 1,
                approvals_resolved: 1,
                planner_requests: 3,
                runtime_events: 12,
            }],
            latest_event_summary: Some("Prior summary".to_string()),
            projects: Vec::new(),
            agent_reports: Vec::new(),
        };

        let runtime = EeveeRuntime::start_with_persisted_state(Some(restored));
        let snapshot = runtime.snapshot();
        let report = &runtime.session_manager.current_report;

        assert_eq!(runtime.owner_location(), Some("Raleigh, North Carolina"));
        assert_eq!(snapshot.active_tasks.len(), 1);
        assert_eq!(report.outstanding_tasks, 1);
        // Zero, not one. The restored fixture's only approval carries
        // `ApprovalStatus::Approved` — he already answered it — and this
        // asserted 1 purely because `pending_approvals()` returned the whole
        // history. "Approvals awaiting you" was the running total of everything
        // he had ever been asked, and it only ever went up.
        assert_eq!(report.pending_approvals, 0);
        assert_eq!(report.runtime_health, "ready");
        let previous = report
            .previous_session
            .as_ref()
            .expect("the prior session should remain structured");
        assert_eq!(previous.session_id, "session-1000");
        assert_eq!(previous.tasks_created, 2);
        assert_eq!(previous.tasks_completed, 1);
        assert_eq!(previous.approvals_requested, 1);
        assert_eq!(previous.planner_requests, 3);
        assert!(
            snapshot
                .recent_activity
                .iter()
                .any(|entry| entry.title == "Previous session restored")
        );
        let context = runtime.conversation_context();
        assert_eq!(
            context.owner_location.as_deref(),
            Some("Raleigh, North Carolina")
        );
        assert_eq!(context.conversation_history.len(), 1);
        assert_eq!(context.conversation_history[0].role, ConversationRole::User);
        assert_eq!(context.conversation_history[0].content, "restore me");
    }

    #[test]
    fn agent_events_synchronize_supervision_and_application_state() {
        use eevee_actions::{AgentEvent, AgentReport, AgentReportStatus, AgentState};
        let mut runtime = EeveeRuntime::start();
        runtime.configure_supervised_agents([("operations".into(), "Operations".into())]);
        runtime
            .register_supervised_job(
                "job-sync",
                "operations",
                "Operations",
                "safe verification",
                "corr-sync",
            )
            .unwrap();
        let apply = |runtime: &mut EeveeRuntime, event: &AgentEvent| {
            runtime.apply_agent_event(
                "operations",
                "Operations",
                "job-sync",
                "safe verification",
                event,
                CorrelationId::new("corr-sync"),
            )
        };
        apply(
            &mut runtime,
            &AgentEvent::StateChanged {
                state: AgentState::Starting,
            },
        );
        apply(
            &mut runtime,
            &AgentEvent::StateChanged {
                state: AgentState::Running,
            },
        );
        apply(&mut runtime, &AgentEvent::Heartbeat { sequence: 1 });
        apply(
            &mut runtime,
            &AgentEvent::ReportRecorded {
                report: AgentReport {
                    id: "report-sync".into(),
                    agent_id: "operations".into(),
                    status: AgentReportStatus::Completed,
                    task: "safe verification".into(),
                    outcome: Some("Read-only evidence confirmed".into()),
                    issue: None,
                    duration_ms: Some(1),
                    artifacts: Vec::new(),
                    verification_evidence: vec!["Read-only evidence".into()],
                    remaining_risks: Vec::new(),
                    approval: None,
                    role_output: serde_json::json!({
                        "plan": [],
                        "jobs": [],
                        "dependencies": [],
                        "priorities": [],
                        "assignments": [],
                        "blockers": [],
                        "escalations": []
                    }),
                    created_at_unix_ms: 1,
                },
            },
        );
        apply(
            &mut runtime,
            &AgentEvent::StateChanged {
                state: AgentState::Completed,
            },
        );
        runtime.supervision.evidence(
            "job-sync",
            "independent_test_receipt:read-only-evidence",
            now_unix_ms(),
        );
        apply(
            &mut runtime,
            &AgentEvent::Completed {
                summary: "Verified result".into(),
            },
        );
        let snapshot = runtime.snapshot();
        assert_eq!(snapshot.supervision.jobs[0].status, JobStatus::Verified);
        assert_eq!(snapshot.supervision.summary.verified_jobs, 1);
        assert_eq!(
            snapshot.application_state.state,
            EeveeApplicationState::Idle
        );
    }

    #[test]
    fn rejected_agent_completion_remains_blocked_and_uncounted() {
        use eevee_actions::{AgentEvent, AgentState};

        let mut runtime = EeveeRuntime::start();
        runtime.configure_supervised_agents([("operations".into(), "Operations".into())]);
        runtime
            .register_supervised_job(
                "job-unverified",
                "operations",
                "Operations",
                "unverified completion",
                "corr-unverified",
            )
            .unwrap();
        let apply = |runtime: &mut EeveeRuntime, event: &AgentEvent| {
            runtime.apply_agent_event(
                "operations",
                "Operations",
                "job-unverified",
                "unverified completion",
                event,
                CorrelationId::new("corr-unverified"),
            )
        };

        apply(
            &mut runtime,
            &AgentEvent::StateChanged {
                state: AgentState::Starting,
            },
        );
        apply(
            &mut runtime,
            &AgentEvent::StateChanged {
                state: AgentState::Running,
            },
        );
        apply(
            &mut runtime,
            &AgentEvent::StateChanged {
                state: AgentState::Completed,
            },
        );
        apply(
            &mut runtime,
            &AgentEvent::Completed {
                summary: "Worker-reported completion without evidence".into(),
            },
        );

        let snapshot = runtime.snapshot();
        let task = snapshot
            .active_tasks
            .iter()
            .find(|task| task.id == "job-unverified")
            .expect("unverified task should remain visible");
        assert_eq!(task.status, TaskStatus::Blocked);
        assert_eq!(task.current_step, "Operations — verification failed");
        assert_eq!(snapshot.supervision.jobs[0].status, JobStatus::Failed);
        assert_eq!(
            snapshot.supervision.jobs[0].verification_status,
            VerificationStatus::Rejected
        );
        assert_eq!(runtime.session_manager.current_session.tasks_completed, 0);
        assert_eq!(
            snapshot.application_state.state,
            EeveeApplicationState::Error
        );
    }

    #[test]
    fn runtime_marks_inflight_tasks_interrupted_after_restart() {
        let mut state = EeveeRuntime::start().persisted_state();
        state.task_history = vec![ActiveTask {
            id: "agent-task-old".into(),
            title: "Old worker".into(),
            status: TaskStatus::Running,
            current_step: "Still running".into(),
        }];
        let runtime = EeveeRuntime::start_with_persisted_state(Some(state));
        let task = &runtime.snapshot().active_tasks[0];
        assert_eq!(task.status, TaskStatus::Blocked);
        assert!(task.current_step.contains("Interrupted"));
    }

    #[test]
    fn clean_agent_utterance_filters_reasoning_and_background_lines() {
        let raw = "I think I need to pause for one more pass.\nI verified the service health in Queens.\n↩ Background task running — I'll resume when it finishes.\n[subagent-0] ⚡ Interrupted during API call.";
        assert_eq!(
            clean_agent_utterance(raw),
            "I verified the service health in Queens."
        );
    }

    #[test]
    fn clean_agent_utterance_keeps_real_failure_reason() {
        let raw = "Hermes Agent could not complete the task: You exceeded your current quota, please check your plan and billing details.\n↩ Background task running — I'll resume when it finishes.";
        assert_eq!(
            clean_agent_utterance(raw),
            "Hermes Agent could not complete the task: You exceeded your current quota, please check your plan and billing details."
        );
    }

    #[test]
    fn summarize_agent_failure_keeps_error_when_cleaning_strips_everything() {
        let raw = "Hermes Agent could not complete the task: You exceeded your current quota, please check your plan and billing details.";
        assert_eq!(
            summarize_agent_failure(raw, ""),
            "Hermes Agent could not complete the task: You exceeded your current quota, please check your plan and billing details."
        );
    }

    #[test]
    fn clear_local_runtime_history_resets_persisted_runtime_state() {
        let mut runtime = EeveeRuntime::start();
        runtime.submit_local_command("create test task");
        runtime.submit_local_command("request approval");

        runtime.clear_local_runtime_history();
        let snapshot = runtime.snapshot();
        let persisted = runtime.persisted_state();

        assert!(snapshot.active_tasks.is_empty());
        assert!(snapshot.pending_approvals.is_empty());
        assert_eq!(persisted.task_history.len(), 0);
        assert_eq!(persisted.approval_history.len(), 0);
        assert!(snapshot.latest_event_summary.contains("cleared"));
    }

    #[test]
    fn eevee_can_manage_its_own_task_projection() {
        let mut runtime = EeveeRuntime::start();
        runtime.submit_local_command("create test task");
        assert_eq!(runtime.clear_active_tasks(), 1);
        assert!(runtime.snapshot().active_tasks.is_empty());

        runtime.submit_local_command("create test task");
        assert_eq!(runtime.dismiss_finished_tasks(), 1);
        assert!(runtime.snapshot().active_tasks.is_empty());
    }

    #[test]
    fn eevee_can_remove_one_running_worker_without_clearing_the_rest() {
        let mut runtime = EeveeRuntime::start();
        runtime.submit_local_command("create test task");
        runtime.submit_local_command("create test task");
        let tasks = runtime.snapshot().active_tasks;
        let removed_id = tasks[0].id.clone();
        let kept_id = tasks[1].id.clone();

        assert_eq!(runtime.remove_active_tasks(&[removed_id]), 1);
        let remaining = runtime.snapshot().active_tasks;
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].id, kept_id);
    }

    #[test]
    fn goal_projection_shows_failed_step_and_only_truthful_resume_action() {
        use eevee_actions::{
            AttemptId, CriterionId, EvidenceExpectation, EvidenceKind, ExecutionFailure,
            FailureCategory, GoalDefinition, GoalId, InvocationId, PlannedGoalStep, StepId,
            SuccessCriterion, ToolAction, ToolInvocationOutcome, ToolInvocationReceipt,
            VerifierReference,
        };

        let registry = ToolRegistry::eevee_defaults();
        let descriptor = registry.descriptor("eevee.workspace.read_file").unwrap();
        let action = ToolAction::from_descriptor(
            descriptor,
            serde_json::json!({"relative_path":"missing.txt"}),
            None,
        )
        .unwrap();
        let criterion = SuccessCriterion {
            id: CriterionId::new("artifact-read").unwrap(),
            description: "The requested artifact was read and verified".into(),
            evidence_kind: EvidenceKind::FileDigest,
            verifier: VerifierReference {
                id: "file-digest".into(),
                version: "1".into(),
            },
            expectation: EvidenceExpectation::PredicatePassed {
                check_id: "artifact-read".into(),
            },
        };
        let goal_id = GoalId::new("projection-retry-goal").unwrap();
        let step_id = StepId::new("projection-retry-step").unwrap();
        let mut service = GoalExecutionService::new();
        service
            .create_goal(
                GoalDefinition {
                    id: goal_id.clone(),
                    owner_request: "Read the private artifact".into(),
                    objective: "Read a durable artifact".into(),
                    owner: "owner".into(),
                    correlation_id: "projection-retry-correlation".into(),
                    max_attempts: 2,
                    success_criteria: vec![criterion.clone()],
                },
                1,
            )
            .unwrap();
        service.start_planning(&goal_id, 2).unwrap();
        service
            .commit_plan(
                &goal_id,
                vec![PlannedGoalStep {
                    id: step_id.clone(),
                    objective: "Read the artifact".into(),
                    depends_on: Vec::new(),
                    action,
                    success_criteria: vec![criterion],
                    max_attempts: 2,
                }],
                2,
            )
            .unwrap();
        let invocation = service
            .begin_step(
                &goal_id,
                &step_id,
                AttemptId::new("projection-retry-attempt").unwrap(),
                InvocationId::new("projection-retry-invocation").unwrap(),
                "artifact-missing",
                3,
            )
            .unwrap();
        service
            .record_tool_receipt(
                &goal_id,
                ToolInvocationReceipt {
                    invocation_id: invocation.invocation_id,
                    outcome: ToolInvocationOutcome::Failed,
                    output: None,
                    failure: Some(ExecutionFailure {
                        category: FailureCategory::Dependency,
                        code: "artifact_not_found".into(),
                        message: "The artifact does not exist".into(),
                        retryable: true,
                    }),
                    started_at_unix_ms: 3,
                    completed_at_unix_ms: 4,
                    provider_receipt_id: None,
                },
                4,
            )
            .unwrap();

        let retryable = service.goal(&goal_id).unwrap();
        let projection = goal_ui_summary(retryable, 9);
        assert_eq!(
            projection.current_step.as_ref().unwrap().status,
            eevee_actions::StepStatus::Failed
        );
        assert!(projection.allowed_actions.contains(&GoalUiAction::Resume));

        let mut ready_before_failed = retryable.clone();
        let plan = ready_before_failed.plan.as_mut().unwrap();
        let mut independent_ready = plan.steps[0].clone();
        independent_ready.id = StepId::new("projection-independent-ready").unwrap();
        independent_ready.status = eevee_actions::StepStatus::Ready;
        independent_ready.attempt_ids.clear();
        independent_ready.current_attempt_id = None;
        independent_ready.completed_at_unix_ms = None;
        plan.steps.insert(0, independent_ready);
        assert_eq!(
            goal_ui_summary(&ready_before_failed, 9)
                .current_step
                .unwrap()
                .status,
            eevee_actions::StepStatus::Failed,
            "a failed step must not be hidden by another ready step"
        );

        let mut permanent = retryable.clone();
        permanent
            .failed_approaches
            .last_mut()
            .unwrap()
            .failure
            .retryable = false;
        assert!(
            !goal_ui_summary(&permanent, 10)
                .allowed_actions
                .contains(&GoalUiAction::Resume)
        );

        let mut missing_material_change_blocker = retryable.clone();
        let blocker = missing_material_change_blocker.blockers.last_mut().unwrap();
        blocker.active = false;
        blocker.resolved_at_unix_ms = Some(5);
        assert!(
            !goal_ui_summary(&missing_material_change_blocker, 11)
                .allowed_actions
                .contains(&GoalUiAction::Resume)
        );
    }

    fn runtime_registered_agent_task(
        id: &str,
        approval_required: bool,
        created_at_unix_ms: u64,
    ) -> eevee_actions::AgentTask {
        registered_tool_agent_task(RegisteredToolAgentTaskRequest {
            task_id: eevee_actions::AgentTaskId::new(format!("task-{id}")).unwrap(),
            goal_id: eevee_actions::GoalId::new(format!("goal-{id}")).unwrap(),
            step_id: eevee_actions::StepId::new(format!("step-{id}")).unwrap(),
            objective: format!("Inspect the registered runtime projection for {id}"),
            tool_id: "eevee.runtime.inspect".into(),
            tool_version: "1.0.0".into(),
            tool_arguments_digest: format!("private-digest-{id}"),
            approval_required,
            idempotency_key: format!("agent-key-{id}"),
            timeout_ms: 1_000,
            created_at_unix_ms,
        })
        .unwrap()
    }

    #[test]
    fn runtime_agent_execution_wrappers_complete_only_with_verified_evidence() {
        let mut runtime = EeveeRuntime::start();
        let now = now_unix_ms();
        let execution_id =
            eevee_actions::AgentExecutionId::new("execution-runtime-vertical").unwrap();
        runtime
            .enqueue_agent_execution(
                execution_id.clone(),
                runtime_registered_agent_task("runtime-vertical", false, now),
                now,
            )
            .unwrap();
        runtime
            .start_agent_execution(
                &execution_id,
                eevee_actions::AgentExecutionAttemptId::new("attempt-runtime-vertical").unwrap(),
                None,
                now + 1,
            )
            .unwrap();
        let receipt = GoalReceiptSummary {
            goal_id: "goal-runtime-vertical".into(),
            status: eevee_actions::GoalStatus::Completed,
            evidence_id: Some("phase3-evidence-runtime-vertical".into()),
            verified: true,
            blocker: None,
        };
        runtime
            .record_agent_execution_result(
                &execution_id,
                registered_tool_worker_result(
                    &receipt,
                    eevee_actions::AgentResourceUsage {
                        wall_clock_ms: 10,
                        tool_calls: 1,
                        output_bytes: 64,
                        cost: eevee_actions::CostAccounting::Unavailable {
                            reason: "Local registered-tool execution has no provider cost meter"
                                .into(),
                        },
                    },
                    now + 2,
                )
                .unwrap(),
                now + 2,
            )
            .unwrap();
        let proof = registered_tool_completion_evidence(
            runtime
                .agent_execution_coordinator()
                .service()
                .execution(&execution_id)
                .unwrap(),
            &receipt,
            now + 3,
        )
        .unwrap();
        let completed = runtime
            .complete_agent_execution_verification(&execution_id, vec![proof], now + 3)
            .unwrap();
        assert_eq!(
            completed.status,
            eevee_actions::AgentExecutionStatus::Completed
        );
        assert_eq!(completed.verified_evidence_ids.len(), 1);
        assert_eq!(runtime.snapshot().agent_executions, vec![completed]);

        let events = serde_json::to_string(&runtime.event_log).unwrap();
        assert!(events.contains("AgentExecutionMetadataRecorded"));
        assert!(!events.contains("private-digest-runtime-vertical"));
        assert!(!events.contains("typed_input"));
    }

    /// The delegation loop, end to end, at the level the owner experiences it.
    ///
    /// `agent_reports` held zero rows for the life of the database while every
    /// individual piece — execution, verification, the report type, the reducer
    /// arm, the table, the UI — was present and correct. The one thing missing
    /// was the join, so a job could run and verify perfectly and still leave the
    /// owner with nothing to look at.
    ///
    /// This test exists at the runtime boundary on purpose. A unit test of the
    /// conversion passes whether or not anything calls it; that is exactly the
    /// failure mode being fixed, and it is the sixth instance of it today.
    #[test]
    fn a_job_running_when_eevee_died_is_settled_and_reported_after_a_restart() {
        // The failure this prevents is the worst shape available: he asks for
        // something, hears "on it", the app restarts, and he never hears
        // another word. Silence is indistinguishable from being ignored.
        let mut runtime = EeveeRuntime::start();
        let job = runtime
            .deputies_mut()
            .start("find out why the fans are loud", 1_000)
            .unwrap();
        let finished = runtime
            .deputies_mut()
            .start("check the build", 1_000)
            .unwrap();
        runtime
            .deputies_mut()
            .finish(&finished.id, Some("green".into()), None, 1_500)
            .unwrap();

        // What she has started on her own, which is what the rate limits read.
        runtime.initiative_mut().record(initiative::Initiative {
            job_id: "deputy-9".into(),
            objective: "look at the failing parser test".into(),
            because: initiative::ObservationKind::TestsBroke,
            started_at_unix_ms: 1_200,
        });

        // Everything crosses the persistence boundary, exactly as it would
        // through sqlite.
        let saved = runtime.persisted_state();
        let round_tripped: PersistedRuntimeState =
            serde_json::from_str(&serde_json::to_string(&saved).unwrap()).unwrap();

        let mut restarted = EeveeRuntime::start();
        restarted.restore_persisted_state(round_tripped);

        // The initiative log survives the restart.
        //
        // It was persisted, loaded, and then silently dropped by
        // `restore_persisted_state` — so the gate that limits self-started work
        // to one at a time, forty-five minutes apart, twelve a day, read an
        // empty log every launch and allowed a fresh job immediately. The
        // launchd scheduler re-saves roughly every minute, so the record was
        // being erased continuously as well.
        //
        // Those limits are the whole safety case for unprompted work, and a
        // counter that resets bounds nothing.
        assert_eq!(
            restarted.initiative().last_start(),
            Some(1_200),
            "the self-started-work record must survive a restart"
        );

        // The one that was running could never finish — its process died with
        // the app — so it is settled with a reason rather than left hanging.
        let orphan = restarted.deputies().get(&job.id).expect("the job survived");
        assert_eq!(orphan.state, deputy::DeputyState::Failed);
        assert!(
            orphan
                .error
                .as_deref()
                .is_some_and(|why| why.contains("restarted")),
            "he is told why, not just that it stopped: {:?}",
            orphan.error
        );
        assert!(!orphan.reported, "and he has not been told yet");

        // The one that had already finished keeps its answer across the
        // restart, which is the whole point of persisting it.
        let done = restarted
            .deputies()
            .get(&finished.id)
            .expect("the finished job survived");
        assert_eq!(done.outcome.as_deref(), Some("green"));

        assert!(
            restarted.deputies().next_to_report().is_some(),
            "something is waiting to be said to him"
        );
    }

    /// Two builds of Eevee, in a row, with his work running across the seam.
    ///
    /// The event he described: "everytime I rebuild and reinstall... the
    /// workers I dispatched died, let me re-task them again without Connor's
    /// manual prompt". Every install replaces the app and the deputies go with
    /// it, and until now the only way that work came back was him noticing it
    /// had vanished and asking a second time.
    #[test]
    fn an_install_re_tasks_the_work_it_killed_and_says_that_it_did() {
        let old_build = relaunch::BuildIdentity {
            version: "0.1.0".into(),
            executable_bytes: 41_000_000,
            built_at_unix_ms: 1_000,
        };
        let new_build = relaunch::BuildIdentity {
            executable_bytes: 41_000_512,
            built_at_unix_ms: 2_000,
            ..old_build.clone()
        };

        let objective = "repair the Tauri desktop IPC event bridge";
        let roster = shipped_company_roster_for_tests();
        let decision = roster::classify(objective, &roster);
        let specialist = roster::SpecialistAssignment::from_decision(&decision)
            .expect("the objective has a genuine specialist");
        let mut before = EeveeRuntime::start_as_build(None, Some(old_build.clone()));
        let job = before
            .deputies_mut()
            .start_routed(objective, 1_000, specialist.clone())
            .unwrap();

        let saved = before.persisted_state();
        assert_eq!(
            saved.last_build.as_ref(),
            Some(&old_build),
            "the build that wrote the database has to be in it"
        );
        // Through sqlite's shape, not around it.
        let round_tripped: PersistedRuntimeState =
            serde_json::from_str(&serde_json::to_string(&saved).unwrap()).unwrap();

        let after = EeveeRuntime::start_as_build(Some(round_tripped), Some(new_build));

        let facts = after.restart_facts();
        assert!(
            facts.restarted_after_update,
            "a rebuild of the same version is still an update"
        );
        assert_eq!(facts.jobs_lost.len(), 1);
        assert_eq!(facts.jobs_retasked.len(), 1);

        // The dead one says an update killed it, and is not offered to the
        // initiative loop as a mystery to go and investigate.
        let killed = after.deputies().get(&job.id).unwrap();
        assert_eq!(killed.state, deputy::DeputyState::Failed);
        assert!(killed.killed_by_update);

        // And the work is running again, without him having said a word.
        let retry = after
            .deputies()
            .get(&facts.jobs_retasked[0].new_id)
            .expect("the replacement exists");
        assert!(retry.is_running());
        assert_eq!(retry.objective, objective);
        assert_eq!(retry.specialist.as_ref(), Some(&specialist));
        assert_eq!(retry.retry_of.as_deref(), Some(job.id.as_str()));

        // The lineage is in the trail, because work that starts itself and
        // cannot be audited is worse than work that does not start itself.
        let trail = after.snapshot().recent_activity;
        assert!(
            trail
                .iter()
                .any(|entry| entry.title.contains("Continued after the update")
                    && entry.title.contains(&job.id)),
            "the retry lineage must be readable: {trail:?}"
        );

        // And she can say it happened.
        let block = facts
            .fact_block(facts.noticed_at_unix_ms)
            .expect("she has something to tell him");
        assert!(block.contains("repair the Tauri desktop IPC event bridge"));
    }

    #[test]
    fn an_install_continues_a_legacy_job_through_the_single_capability() {
        let old_build = relaunch::BuildIdentity {
            version: "0.1.0".into(),
            executable_bytes: 41_000_000,
            built_at_unix_ms: 1_000,
        };
        let new_build = relaunch::BuildIdentity {
            executable_bytes: 41_000_512,
            built_at_unix_ms: 2_000,
            ..old_build.clone()
        };
        let mut before = EeveeRuntime::start_as_build(None, Some(old_build));
        before
            .deputies_mut()
            .start("repair the Tauri desktop IPC event bridge", 1_000)
            .unwrap();

        let after = EeveeRuntime::start_as_build(Some(before.persisted_state()), Some(new_build));
        let facts = after.restart_facts();
        assert_eq!(facts.jobs_retasked.len(), 1);
        assert!(facts.jobs_given_up.is_empty());
        let retry = after
            .deputies()
            .get(&facts.jobs_retasked[0].new_id)
            .expect("the single task-scoped capability continues the work");
        assert!(retry.is_running());
        assert_eq!(retry.specialist, None);
        assert_eq!(retry.retry_of.as_deref(), Some("job-1"));
    }

    #[test]
    fn the_same_build_starting_twice_is_not_an_update() {
        // He restarts her for a hundred reasons that are not installs — a
        // crash, a reboot, quitting her. Calling those updates would have her
        // announce one every time, and re-task work he never asked for twice.
        let build = relaunch::BuildIdentity {
            version: "0.1.0".into(),
            executable_bytes: 41_000_000,
            built_at_unix_ms: 1_000,
        };
        let mut before = EeveeRuntime::start_as_build(None, Some(build.clone()));
        before
            .deputies_mut()
            .start("source the clips", 1_000)
            .unwrap();

        let after = EeveeRuntime::start_as_build(Some(before.persisted_state()), Some(build));

        assert!(!after.restart_facts().restarted_after_update);
        assert!(after.restart_facts().jobs_retasked.is_empty());
        assert!(after.deputies().running().is_empty());
    }

    #[test]
    fn a_first_launch_that_cannot_tell_reports_no_update() {
        // A database written before builds were recorded, or an executable she
        // cannot read. "Cannot tell" has to read as "no update": the other way
        // round, every first launch after this ships is a false alarm and three
        // deputies start on their own.
        let mut before = EeveeRuntime::start_as_build(None, None);
        before
            .deputies_mut()
            .start("source the clips", 1_000)
            .unwrap();
        let mut saved = before.persisted_state();
        saved.last_build = None;

        let after = EeveeRuntime::start_as_build(
            Some(saved),
            Some(relaunch::BuildIdentity {
                version: "0.1.0".into(),
                executable_bytes: 1,
                built_at_unix_ms: 1,
            }),
        );

        assert!(!after.restart_facts().restarted_after_update);
        assert!(after.restart_facts().jobs_retasked.is_empty());
    }

    #[test]
    fn a_verified_execution_leaves_a_report_the_owner_can_read() {
        let mut runtime = EeveeRuntime::start();
        let now = now_unix_ms();

        assert!(
            runtime.snapshot().agent_reports.is_empty(),
            "a fresh runtime has delegated nothing and must claim nothing"
        );

        let execution_id = eevee_actions::AgentExecutionId::new("execution-report-loop").unwrap();
        runtime
            .enqueue_agent_execution(
                execution_id.clone(),
                runtime_registered_agent_task("report-loop", false, now),
                now,
            )
            .unwrap();
        runtime
            .start_agent_execution(
                &execution_id,
                eevee_actions::AgentExecutionAttemptId::new("attempt-report-loop").unwrap(),
                None,
                now + 1,
            )
            .unwrap();

        // Still running: a report now would be a claim about work that has not
        // finished, which is the one thing she is forbidden to do.
        assert!(
            runtime.snapshot().agent_reports.is_empty(),
            "an unfinished execution must not report"
        );

        let receipt = GoalReceiptSummary {
            goal_id: "goal-report-loop".into(),
            status: eevee_actions::GoalStatus::Completed,
            evidence_id: Some("phase3-evidence-report-loop".into()),
            verified: true,
            blocker: None,
        };
        runtime
            .record_agent_execution_result(
                &execution_id,
                registered_tool_worker_result(
                    &receipt,
                    eevee_actions::AgentResourceUsage {
                        wall_clock_ms: 10,
                        tool_calls: 1,
                        output_bytes: 64,
                        cost: eevee_actions::CostAccounting::Unavailable {
                            reason: "Local registered-tool execution has no provider cost meter"
                                .into(),
                        },
                    },
                    now + 2,
                )
                .unwrap(),
                now + 2,
            )
            .unwrap();
        let proof = registered_tool_completion_evidence(
            runtime
                .agent_execution_coordinator()
                .service()
                .execution(&execution_id)
                .unwrap(),
            &receipt,
            now + 5,
        )
        .unwrap();
        runtime
            .complete_agent_execution_verification(&execution_id, vec![proof], now + 5)
            .unwrap();

        let reports = runtime.snapshot().agent_reports;
        assert_eq!(
            reports.len(),
            1,
            "the finished job filed exactly one report"
        );
        let report = &reports[0];
        assert_eq!(report.id, "execution-report-loop");
        assert_eq!(report.status, eevee_actions::AgentReportStatus::Completed);
        assert!(
            report.task.contains("registered runtime projection"),
            "the report says what the job was, not just that there was one: {}",
            report.task
        );
        assert_eq!(
            report.verification_evidence.len(),
            1,
            "the evidence that justified the claim travels with it"
        );
        assert_eq!(
            report.duration_ms,
            Some(5),
            "how long it took, measured from enqueue to verified"
        );

        // And it is in the trail, not only in the read model — the reducer arm
        // notes the activity, so the ledger shows the delegation happened.
        let events = serde_json::to_string(&runtime.event_log).unwrap();
        assert!(
            events.contains("AgentTaskCompleted"),
            "the report is durable — a domain event reaches audit_log, which is \
             what the trail view reads, so it is still findable tomorrow"
        );
        assert!(
            events.contains("agent-report-execution-report-loop"),
            "and it is correlated back to the execution that produced it"
        );
        assert!(
            !events.contains("private-digest-report-loop"),
            "reporting must not leak the private argument digest"
        );
    }

    /// A job that stopped to ask reports the ask, not the word "blocked".
    ///
    /// This is the half that matters most. A delegation that quietly fails is
    /// worse than one that never ran, because the owner is left believing it is
    /// still working. And a report that says only "blocked" sends him back to
    /// the logs, which is the exact situation the trail was built to end — so
    /// the smallest action he could take to unblock it has to survive the trip.
    #[test]
    fn a_blocked_execution_reports_what_it_needs_from_him() {
        let mut runtime = EeveeRuntime::start();
        let now = now_unix_ms();
        let execution_id = eevee_actions::AgentExecutionId::new("execution-blocked-loop").unwrap();
        runtime
            .enqueue_agent_execution(
                execution_id.clone(),
                runtime_registered_agent_task("blocked-loop", false, now),
                now,
            )
            .unwrap();
        runtime
            .start_agent_execution(
                &execution_id,
                eevee_actions::AgentExecutionAttemptId::new("attempt-blocked-loop").unwrap(),
                None,
                now + 1,
            )
            .unwrap();
        runtime
            .block_agent_execution(
                &execution_id,
                eevee_actions::AgentExecutionBlocker {
                    code: "missing_credential".into(),
                    message: "The channel's upload credential has expired".into(),
                    smallest_owner_action: Some("Re-authorise the YouTube account".into()),
                    recorded_at_unix_ms: now + 2,
                },
                now + 2,
            )
            .unwrap();

        let reports = runtime.snapshot().agent_reports;
        assert_eq!(reports.len(), 1, "stopping to ask is still worth reporting");
        let report = &reports[0];
        assert_eq!(report.status, eevee_actions::AgentReportStatus::Blocked);
        let issue = report
            .issue
            .as_deref()
            .expect("a blocked report has a reason");
        assert!(
            issue.contains("credential has expired"),
            "the reason survives: {issue}"
        );
        assert!(
            issue.contains("Re-authorise the YouTube account"),
            "and so does the one thing he can do about it: {issue}"
        );

        let events = serde_json::to_string(&runtime.event_log).unwrap();
        assert!(
            events.contains("blocked: The channel"),
            "the trail says blocked rather than failed — a crew that stopped to \
             ask did not get it wrong"
        );
    }

    #[test]
    fn runtime_restart_recovers_interrupted_agent_execution_without_completion() {
        let mut runtime = EeveeRuntime::start();
        let now = now_unix_ms();
        let execution_id =
            eevee_actions::AgentExecutionId::new("execution-runtime-restart").unwrap();
        runtime
            .enqueue_agent_execution(
                execution_id.clone(),
                runtime_registered_agent_task("runtime-restart", false, now),
                now,
            )
            .unwrap();
        runtime
            .start_agent_execution(
                &execution_id,
                eevee_actions::AgentExecutionAttemptId::new("attempt-runtime-restart").unwrap(),
                None,
                now + 1,
            )
            .unwrap();

        let restored = EeveeRuntime::start_with_persisted_state(Some(runtime.persisted_state()));
        let record = restored
            .agent_execution_coordinator()
            .service()
            .execution(&execution_id)
            .unwrap();
        assert_eq!(
            record.status,
            eevee_actions::AgentExecutionStatus::Verifying
        );
        assert!(record.completed_at_unix_ms.is_none());
        assert!(record.evidence.is_empty());
        assert!(restored.event_log.iter().any(|event| matches!(
            event.payload,
            EventPayload::Domain(DomainEvent::AgentExecutionRecoveryDecided { .. })
        )));
    }

    #[test]
    fn runtime_agent_approval_is_bound_to_one_exact_execution() {
        let mut runtime = EeveeRuntime::start();
        let now = now_unix_ms();
        let first = eevee_actions::AgentExecutionId::new("execution-approval-first").unwrap();
        let second = eevee_actions::AgentExecutionId::new("execution-approval-second").unwrap();
        runtime
            .enqueue_agent_execution(
                first.clone(),
                runtime_registered_agent_task("approval-first", true, now),
                now,
            )
            .unwrap();
        runtime
            .enqueue_agent_execution(
                second.clone(),
                runtime_registered_agent_task("approval-second", true, now),
                now,
            )
            .unwrap();
        let approval_id = runtime
            .request_agent_execution_approval(&first, now + 1)
            .unwrap();
        assert!(
            runtime
                .resolve_agent_execution_approval(&second, &approval_id, true, "owner", now + 2,)
                .is_err()
        );
        runtime
            .resolve_agent_execution_approval(&first, &approval_id, true, "owner", now + 2)
            .unwrap();
        let started = runtime
            .start_agent_execution(
                &first,
                eevee_actions::AgentExecutionAttemptId::new("attempt-approval-first").unwrap(),
                Some(&approval_id),
                now + 3,
            )
            .unwrap();
        assert_eq!(started.status, eevee_actions::AgentExecutionStatus::Running);
    }

    #[test]
    fn runtime_agent_execution_snapshot_is_bounded() {
        let mut runtime = EeveeRuntime::start();
        let now = now_unix_ms();
        for index in 0..(MAX_AGENT_EXECUTION_UI_PROJECTIONS + 9) {
            let id = format!("bounded-{index:02}");
            runtime
                .enqueue_agent_execution(
                    eevee_actions::AgentExecutionId::new(format!("execution-{id}")).unwrap(),
                    runtime_registered_agent_task(&id, false, now),
                    now,
                )
                .unwrap();
        }
        let projections = runtime.snapshot().agent_executions;
        assert_eq!(projections.len(), MAX_AGENT_EXECUTION_UI_PROJECTIONS);
        assert!(
            projections
                .iter()
                .all(|projection| projection.status == eevee_actions::AgentExecutionStatus::Queued)
        );
    }

    // =======================================================================
    // Capture: the owner tells Eevee something, and it is still there later
    // =======================================================================

    /// One owner turn through the real path, not a direct call into
    /// `MemoryService`. Capture has to work where the owner actually speaks.
    fn owner_says(runtime: &mut EeveeRuntime, utterance: &str) {
        runtime.record_conversation_exchange(
            utterance,
            "Noted.",
            ConversationEntryType::AdvisoryResponse,
        );
    }

    fn captures(runtime: &EeveeRuntime) -> Vec<MemoryEntry> {
        let mut entries = runtime
            .memory
            .inspect_memories(true)
            .into_iter()
            .filter(|entry| entry.provenance.actor_id == OWNER_CAPTURE_ACTOR)
            .collect::<Vec<_>>();
        entries.sort_by_key(|entry| entry.created_at_unix_ms);
        entries
    }

    fn memory_events(runtime: &EeveeRuntime) -> String {
        runtime
            .event_log
            .iter()
            .filter(|event| {
                matches!(
                    event.payload,
                    EventPayload::Domain(DomainEvent::MemoryRecordChanged { .. })
                        | EventPayload::Audit(AuditEvent::MemoryMutationRecorded { .. })
                )
            })
            .map(|event| serde_json::to_string(event).unwrap())
            .collect()
    }

    fn set_memory_settings(runtime: &mut EeveeRuntime, apply: impl Fn(&mut OwnerMemorySettings)) {
        let mut settings = runtime.owner_memory_settings().clone();
        apply(&mut settings);
        let revision = runtime.snapshot_revision;
        runtime
            .update_owner_memory_settings(settings, revision)
            .unwrap();
    }

    #[test]
    fn an_explicit_instruction_becomes_a_confirmed_memory_and_reaches_the_next_turn() {
        // The whole complaint in one test: he says it, and it survives the
        // turn it was said in.
        let mut runtime = EeveeRuntime::start();
        owner_says(
            &mut runtime,
            "Remember that the roofer is called Dave Whitton.",
        );

        let captured = captures(&runtime);
        assert_eq!(captured.len(), 1);
        let entry = &captured[0];
        assert_eq!(entry.content, "the roofer is called Dave Whitton");
        assert_eq!(entry.kind, MemoryKind::Fact);
        assert_eq!(entry.category, MemoryCategory::User);
        // An explicit owner statement is confirmed on arrival — he is the
        // authority on what he just said, so there is nothing left to verify.
        assert_eq!(entry.lifecycle, MemoryLifecycle::Confirmed);
        assert_eq!(entry.verification_status, MemoryVerification::Verified);
        assert_eq!(entry.provenance.source_type, MemorySourceType::Owner);
        assert_eq!(entry.provenance.basis, MemorySourceBasis::Explicit);
        assert_eq!(entry.sensitivity, MemorySensitivity::Personal);
        // The trigger travels with the record, so a wrong capture can be
        // explained rather than argued about.
        assert_eq!(entry.structured_payload["cue"], "remember that");

        let context = runtime.conversation_context_for("Who is the roofer again?");
        assert!(
            context
                .recent_memories
                .iter()
                .any(|memory| memory.content.contains("Dave Whitton")),
            "the captured fact must reach the turn: {:?}",
            context.recent_memories
        );
    }

    #[test]
    fn a_stated_preference_reaches_the_turn_as_a_preference() {
        let mut runtime = EeveeRuntime::start();
        owner_says(&mut runtime, "I prefer Celsius for temperature.");

        let captured = captures(&runtime);
        assert_eq!(captured.len(), 1);
        assert_eq!(captured[0].kind, MemoryKind::Preference);
        assert_eq!(captured[0].content, "I prefer Celsius for temperature");

        let context = runtime.conversation_context_for("What's it like outside?");
        assert!(
            context
                .user_preferences
                .iter()
                .any(|preference| preference.value.contains("Celsius"))
        );
        // Preferences have their own array; carrying the same sentence twice
        // would spend the turn's budget on a duplicate.
        assert!(
            context
                .recent_memories
                .iter()
                .all(|memory| !memory.content.contains("Celsius"))
        );
    }

    #[test]
    fn ordinary_conversation_writes_nothing_to_memory() {
        // Precision is the whole design. A store full of these is worse than
        // an empty one, because every one of them competes in every future
        // retrieval.
        let mut runtime = EeveeRuntime::start();
        for utterance in [
            "What's the weather doing tomorrow?",
            "That deploy went badly.",
            "Open the Music app.",
            "I like that idea.",
            "Call Dave and tell him the deadline moved.",
            "Remember when we argued about the units?",
            "Remember to call the roofer this afternoon",
            "We should probably move the meeting.",
        ] {
            owner_says(&mut runtime, utterance);
        }
        assert!(captures(&runtime).is_empty());
    }

    /// A sentence that merely *contains* a correction phrase must not retire
    /// an unrelated fact.
    ///
    /// Both of these were reproduced against the shipped code before the
    /// share-based link replaced a bare `overlap > 0`. The first deleted an
    /// alarm code because it shared the word "office" with a sentence about
    /// chairs; the second made "who is the roofer" unanswerable because a note
    /// about a phone number shared the man's name. In each case the owner
    /// would have discovered it only by asking a question Eevee could no
    /// longer answer, which is why this is the worst failure mode in the
    /// module and why it is pinned here.
    #[test]
    fn a_correction_phrase_about_something_else_retires_nothing() {
        // Note the fixture avoids an actual alarm code, because the credential
        // check now refuses one outright — see
        // `numeric_credentials_are_refused_without_an_announcing_cue`. The
        // supersession defect is independent of that and needs two facts that
        // both survive capture.
        let mut runtime = EeveeRuntime::start();
        owner_says(
            &mut runtime,
            "Remember that the office plants get watered on Eevees.",
        );
        owner_says(
            &mut runtime,
            "Remember that I changed my mind about the office chairs.",
        );
        let captured = captures(&runtime);
        assert_eq!(captured.len(), 2);
        assert!(
            captured.iter().all(|entry| entry.superseded_by.is_none()),
            "an unrelated correction phrase retired a live fact",
        );

        let mut runtime = EeveeRuntime::start();
        owner_says(
            &mut runtime,
            "Remember that the roofer is called Dave Whitton.",
        );
        owner_says(
            &mut runtime,
            "Remember that Dave Whitton no longer answers his old number.",
        );
        let captured = captures(&runtime);
        assert_eq!(captured.len(), 2);
        assert!(
            captured.iter().all(|entry| entry.superseded_by.is_none()),
            "an addition about the same person retired the fact identifying him",
        );
    }

    /// Credential material with no announcing cue must still be refused.
    ///
    /// The lexical cue list could not see either of these. "my Visa is …" has
    /// no credential cue at all (the only "visa" entry is `"visa status"`, an
    /// immigration topic), and "my banking PIN for Chase" contains neither
    /// `"pin is"` nor `"my pin"` as a substring. Both were stored verbatim in
    /// durable memory before the structural check.
    #[test]
    fn numeric_credentials_are_refused_without_an_announcing_cue() {
        for utterance in [
            "Remember that my Visa is 4111 1111 1111 1111.",
            "Remember that my banking PIN for Chase is 8812.",
            "Remember that the alarm code is 4417 for the side door.",
        ] {
            let mut runtime = EeveeRuntime::start();
            owner_says(&mut runtime, utterance);
            assert!(
                captures(&runtime).is_empty(),
                "credential material was stored: {utterance}",
            );
        }
    }

    /// The structural check must not swallow ordinary facts that carry digits.
    #[test]
    fn ordinary_numbers_are_still_remembered() {
        for utterance in [
            "Remember that the Halden contract renews on the fourteenth.",
            "Remember that the office is on the third floor at 200 Bellevue Avenue.",
            "Remember that my flight lands at 6:40 and the train takes 55 minutes.",
        ] {
            let mut runtime = EeveeRuntime::start();
            owner_says(&mut runtime, utterance);
            assert_eq!(
                captures(&runtime).len(),
                1,
                "an ordinary fact was refused as a credential: {utterance}",
            );
        }
    }

    #[test]
    fn a_correction_supersedes_the_memory_it_replaces() {
        let mut runtime = EeveeRuntime::start();
        owner_says(&mut runtime, "I prefer Celsius for temperature.");
        owner_says(
            &mut runtime,
            "Actually, I prefer Fahrenheit for temperature.",
        );

        let captured = captures(&runtime);
        assert_eq!(captured.len(), 2);
        let (old, new) = (&captured[0], &captured[1]);
        assert!(old.content.contains("Celsius"));
        assert!(new.content.contains("Fahrenheit"));
        // Retired, not deleted: the history is still on the record, it simply
        // stops competing with the statement that replaced it.
        assert_eq!(old.superseded_by.as_deref(), Some(new.id.as_str()));
        assert_eq!(old.lifecycle, MemoryLifecycle::Stale);
        assert!(new.superseded_by.is_none());

        let context = runtime.conversation_context_for("What's it like outside?");
        assert!(
            context
                .user_preferences
                .iter()
                .any(|preference| preference.value.contains("Fahrenheit"))
        );
        assert!(
            context
                .user_preferences
                .iter()
                .all(|preference| !preference.value.contains("Celsius")),
            "the superseded preference must not still be offered"
        );

        assert!(memory_events(&runtime).contains("supersede"));
    }

    #[test]
    fn an_unrelated_correction_supersedes_nothing() {
        // The link has to be lexical. Every preference contains "prefer", and
        // letting the cue count would make any correction retire any
        // preference — which silently deletes something true.
        let mut runtime = EeveeRuntime::start();
        owner_says(&mut runtime, "I prefer Celsius for temperature.");
        owner_says(
            &mut runtime,
            "Actually, I prefer the shorter summary format.",
        );

        let captured = captures(&runtime);
        assert_eq!(captured.len(), 2);
        assert!(captured.iter().all(|entry| entry.superseded_by.is_none()));
    }

    #[test]
    fn a_spoken_correction_never_retires_an_agents_verified_procedure() {
        // Supersession is restricted to prior captures. An agent's recorded
        // experience is not something a passing remark may retire.
        let mut runtime = EeveeRuntime::start();
        let procedure = runtime
            .remember_preference(
                "temperature".into(),
                None,
                "The temperature probe reports in Celsius".into(),
                "supervision".into(),
            )
            .unwrap();
        owner_says(
            &mut runtime,
            "Actually, I prefer Fahrenheit for temperature.",
        );

        assert!(
            runtime
                .memory
                .inspect_memory(&procedure.id)
                .unwrap()
                .superseded_by
                .is_none()
        );
    }

    #[test]
    fn every_owner_control_blocks_capture_outright() {
        // Off means never written, not written and hidden.
        for disable in [
            |settings: &mut OwnerMemorySettings| settings.memory_enabled = false,
            |settings: &mut OwnerMemorySettings| settings.learning_enabled = false,
        ] {
            let mut runtime = EeveeRuntime::start();
            set_memory_settings(&mut runtime, disable);
            owner_says(
                &mut runtime,
                "Remember that the roofer is called Dave Whitton.",
            );
            owner_says(&mut runtime, "From now on brief me at seven, not eight.");
            owner_says(&mut runtime, "I prefer Celsius for temperature.");
            assert!(captures(&runtime).is_empty());
        }
    }

    #[test]
    fn sensitive_topics_wait_for_the_control_that_governs_them() {
        let mut runtime = EeveeRuntime::start();
        owner_says(
            &mut runtime,
            "Remember that my doctor is Anna Reyes at the Mercy clinic.",
        );
        assert!(
            captures(&runtime).is_empty(),
            "health detail must wait for allow_sensitive_storage"
        );
        assert!(
            runtime
                .recent_activity
                .iter()
                .any(|entry| entry.title == "Memory capture refused"),
            "the refusal has to be visible, not silent"
        );

        set_memory_settings(&mut runtime, |settings| {
            settings.allow_sensitive_storage = true;
        });
        owner_says(
            &mut runtime,
            "Remember that my doctor is Anna Reyes at the Mercy clinic.",
        );
        let captured = captures(&runtime);
        assert_eq!(captured.len(), 1);
        assert_eq!(captured[0].sensitivity, MemorySensitivity::Sensitive);
    }

    /// What Eevee refuses to remember must not survive in the archive.
    ///
    /// The archive is durable, searchable, and replayed into the model prompt
    /// through `ConversationRecall`, which survives `boundedRuntimeContext` and
    /// lands inside the block labelled "Trusted Eevee runtime context". Before
    /// this gate it checked only `memory_enabled`, and `note_conversation`
    /// archives one line BEFORE it captures — so a refused password was
    /// written verbatim, Eevee logged "nothing was stored", and the sentence
    /// reached the provider anyway. The refusal message is what made it look
    /// safe.
    #[test]
    fn what_capture_refuses_is_not_archived_either() {
        let mut runtime = EeveeRuntime::start();
        owner_says(
            &mut runtime,
            "Remember that my password for the ops box is hunter2-correct-horse.",
        );
        assert!(captures(&runtime).is_empty());
        let archived = runtime.conversation_archive();
        assert!(
            !archived
                .exchanges()
                .iter()
                .any(|exchange| exchange.owner_said.contains("hunter2")),
            "a refused credential survived in the conversation archive",
        );

        // Same for the sensitivity switch, which is worse because the refusal
        // reads to the owner as the control working.
        let mut runtime = EeveeRuntime::start();
        set_memory_settings(&mut runtime, |settings| {
            settings.allow_sensitive_storage = false;
        });
        owner_says(
            &mut runtime,
            "Remember that my doctor put me on lithium for bipolar disorder.",
        );
        let archived = runtime.conversation_archive();
        assert!(
            !archived
                .exchanges()
                .iter()
                .any(|exchange| exchange.owner_said.contains("lithium")),
            "sensitive content refused by the owner's switch survived in the archive",
        );

        // And learning_enabled must stop the archive, not just the store.
        let mut runtime = EeveeRuntime::start();
        set_memory_settings(&mut runtime, |settings| {
            settings.learning_enabled = false;
        });
        owner_says(
            &mut runtime,
            "Remember that the Halden contract renews in March.",
        );
        assert!(
            runtime.conversation_archive().is_empty(),
            "the archive kept writing with learning disabled",
        );
    }

    #[test]
    fn verified_project_continuity_language_remains_archivable() {
        let mut runtime = EeveeRuntime::start();
        let reply = "Eevee Mark 2 is registered as an active application project in the local repository Eevee-Mark-2. Its recorded purpose is continuity-test. The current Git state is active on master at 2aa88b8a (Initialize continuity test); the owner checkout is clean. The last worker result passed local_repository_git_v1 for agent-task-job-573 and its isolated checkout was retired; 3 earlier reconciliation verification failures are superseded by that pass. There is no current repository blocker. The committed project state currently contains README.md. You decided to keep it local-only: Git is initialized and no remote is configured.";
        assert_eq!(memory::statement_reveals_credential(reply), None);
        assert_ne!(
            memory::statement_sensitivity(reply),
            MemorySensitivity::Sensitive
        );
        runtime.record_conversation_exchange(
            "Where were we with Mark 2?",
            reply,
            ConversationEntryType::AdvisoryResponse,
        );

        assert_eq!(runtime.conversation_archive().len(), 1);
        assert!(
            runtime.conversation_archive().exchanges()[0]
                .eevee_said
                .as_deref()
                .is_some_and(|reply| reply.contains("no remote is configured"))
        );
    }

    #[test]
    fn a_spoken_credential_is_refused_and_the_refusal_is_audited() {
        let mut runtime = EeveeRuntime::start();
        owner_says(
            &mut runtime,
            "Remember that my password is the dog's name and the year we moved.",
        );

        assert!(captures(&runtime).is_empty());
        let events = memory_events(&runtime);
        // Recorded, because a silent refusal is indistinguishable from a
        // capture that never fired — and named by detector family only, so the
        // audit trail never carries the words that tripped it.
        assert!(events.contains("capture_refused_spoken_credential"));
        assert!(!events.contains("password"));
        assert!(!events.contains("dog"));
    }

    #[test]
    fn a_high_entropy_token_is_refused_even_without_an_announcement() {
        let mut runtime = EeveeRuntime::start();
        owner_says(
            &mut runtime,
            "Remember that the staging service uses sk-live-9f2Ab7QzT4xR8mKpLw3ZnV6cYd1H.",
        );
        assert!(captures(&runtime).is_empty());
        assert!(memory_events(&runtime).contains("capture_refused"));
    }

    // =======================================================================
    // Recall the model can ask for
    // =======================================================================

    #[test]
    fn the_model_can_ask_for_a_preference_by_name() {
        let mut runtime = EeveeRuntime::start();
        owner_says(&mut runtime, "I prefer Celsius for temperature.");

        let response = runtime.recall_memory_for_model(MemoryRecallRequest {
            query: "temperature units".into(),
            scope: MemoryRecallScope::Preferences,
            ..MemoryRecallRequest::default()
        });

        assert_eq!(response.status, "recalled");
        assert!(!response.found_nothing);
        assert!(!response.memory_disabled);
        assert_eq!(response.memories.len(), 1);
        assert!(response.memories[0].content.contains("Celsius"));
        // Provenance travels with it: the model must be able to tell "you told
        // me this" from "I worked this out".
        assert!(response.memories[0].source.starts_with("owner:"));
        assert!(!response.memories[0].recorded_at_local.is_empty());
    }

    #[test]
    fn asking_what_they_decided_reaches_what_was_actually_said() {
        // The scope the tool offers for exactly this question used to filter on
        // `(MemoryCategory::Interaction, MemoryKind::Decision)` — a pair no
        // production path writes — so "what did we decide about the deploy
        // window?" returned a successful lookup that found nothing, while the
        // decision sat verbatim in the archive the scope did not search. The
        // confident falsehood `found_nothing` exists to prevent.
        let mut runtime = EeveeRuntime::start();
        owner_says(
            &mut runtime,
            "Let us agree the deploy window is Thursday mornings.",
        );

        let response = runtime.recall_memory_for_model(MemoryRecallRequest {
            query: "deploy window".into(),
            scope: MemoryRecallScope::Decisions,
            ..MemoryRecallRequest::default()
        });

        assert_eq!(response.status, "recalled");
        assert!(
            !response.found_nothing,
            "the decision is on record and the scope built to find it must find it"
        );
        assert!(
            !response.exchanges.is_empty(),
            "a decision they reached out loud lives in the archive"
        );
    }

    #[test]
    fn the_model_can_ask_for_what_was_actually_said() {
        let mut runtime = EeveeRuntime::start();
        owner_says(
            &mut runtime,
            "The roof over the west wing is still leaking.",
        );

        let response = runtime.recall_memory_for_model(MemoryRecallRequest {
            query: "roof leak".into(),
            scope: MemoryRecallScope::PastConversation,
            ..MemoryRecallRequest::default()
        });

        assert!(response.memories.is_empty());
        assert_eq!(response.exchanges.len(), 1);
        // Verbatim. A paraphrase handed back under his name is a memory he
        // never gave.
        assert_eq!(
            response.exchanges[0].owner_said,
            "The roof over the west wing is still leaking."
        );
        assert!(
            response.exchanges[0]
                .matched_terms
                .contains(&"roof".to_string())
        );
    }

    #[test]
    fn an_empty_result_says_so_instead_of_inventing_one() {
        let mut runtime = EeveeRuntime::start();
        owner_says(&mut runtime, "I prefer Celsius for temperature.");

        let response = runtime.recall_memory_for_model(MemoryRecallRequest {
            query: "submarine refit schedule".into(),
            ..MemoryRecallRequest::default()
        });

        assert!(response.found_nothing);
        assert!(response.memories.is_empty());
        assert!(response.exchanges.is_empty());
        assert!(!response.memory_disabled);
    }

    #[test]
    fn recall_reports_a_disabled_switch_as_something_other_than_emptiness() {
        // "I am not permitted to look" and "there is nothing there" are
        // different answers, and Eevee must never say the second when the
        // first is true.
        let mut runtime = EeveeRuntime::start();
        owner_says(&mut runtime, "I prefer Celsius for temperature.");
        set_memory_settings(&mut runtime, |settings| settings.memory_enabled = false);

        let response = runtime.recall_memory_for_model(MemoryRecallRequest {
            query: "temperature units".into(),
            ..MemoryRecallRequest::default()
        });

        assert!(response.memory_disabled);
        assert!(response.found_nothing);
        assert!(response.memories.is_empty());
    }

    #[test]
    fn a_spoken_time_reference_is_resolved_and_named() {
        // Resolved on the owner's clock by the runtime, never by the model —
        // and named back, so a misread reference is visible rather than
        // silent.
        let mut runtime = EeveeRuntime::start();
        let response = runtime.recall_memory_for_model(MemoryRecallRequest {
            query: "the roof".into(),
            time_expression: Some("last Tuesday".into()),
            ..MemoryRecallRequest::default()
        });

        let window = response.resolved_window.expect("last Tuesday must resolve");
        assert_eq!(window.expression, "last tuesday");
        assert!(!window.label.is_empty());
        assert!(window.end_unix_ms > window.start_unix_ms);
    }
}
