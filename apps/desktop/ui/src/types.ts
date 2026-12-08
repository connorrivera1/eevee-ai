import type {
  RecommendationEvaluationView,
  RecommendationProactivity,
  RecommendationView,
} from "./recommendationModel";
import type { AgentExecutionView } from "./agentExecutionModel";
import type { SchedulingView } from "./schedulingModel";

export type EeveeVisualState =
  | "dormant"
  | "waking"
  | "greeting"
  | "idle"
  | "listening"
  | "thinking"
  | "dispatching"
  | "monitoring"
  | "speaking"
  | "awaiting_approval"
  | "assisting"
  | "warning"
  | "error"
  | "sleeping";

export type EeveeStateEvent =
  | "listening_started"
  | "listening_stopped"
  | "assist_started"
  | "assist_finished"
  | "warning_raised"
  | "failure_raised"
  | "recovered"
  | "sleep_requested"
  | "wake_requested";

export interface ApplicationStateSnapshot {
  state: EeveeVisualState;
  sequence: number;
  reason: string;
}

export interface ActiveTask {
  id: string;
  title: string;
  status: string;
  current_step: string;
}

export interface PendingApproval {
  id: string;
  actor: string;
  capability: string;
  scope: string;
  reason: string;
  status: string;
  binding?: {
    goal_id: string;
    step_id: string;
    tool_invocation_id: string;
    proposed_action: string;
    consequence: string;
    exact_scope: string;
    expires_at_unix_ms: number;
    authorization: "single_use" | { standing: { scope_digest: string } };
    /// The literal thing being approved — a shell command, a patch, a
    /// process's identity — for the actions a single sentence cannot describe.
    /// Absent on bindings persisted before the field existed.
    detail?: ApprovalDetailSection[];
  };
}

export interface ApprovalDetailSection {
  heading: string;
  kind: "diff" | "command" | "plain";
  body: string;
}

export interface ConversationEntry {
  id: string;
  speaker: string;
  message: string;
  entry_type: string;
}

export interface MemorySummary {
  total_memories: number;
  verified_procedures: number;
  pending_corrections: number;
  unreported_updates: number;
  recent_incidents: number;
}

export type MemoryKind =
  | "preference"
  | "goal"
  | "project"
  | "decision"
  | "long_term_plan"
  | "routine"
  | "fact"
  | "temporary"
  | "tool_state"
  | "conversation"
  | "legacy";

export type MemoryCategory =
  | "user"
  | "operational"
  | "analytical"
  | "interaction";

export type MemorySourceType =
  | "owner"
  | "runtime"
  | "agent"
  | "tool"
  | "external_provider"
  | "legacy";

export type MemorySourceBasis = "explicit" | "inferred" | "external";

export interface MemoryProvenanceView {
  source_type: MemorySourceType;
  basis: MemorySourceBasis;
  actor_id: string;
  source_reference?: string | null;
  observed_at_unix_ms: number;
}

export type MemorySensitivity =
  | "public"
  | "personal"
  | "sensitive"
  | "secret"
  | "high_risk";

export type MemoryLifecycle =
  | "observed"
  | "candidate"
  | "inferred"
  | "proposed"
  | "confirmed"
  | "active"
  | "stale"
  | "expired"
  | "rejected"
  | "deleted";

export interface MemoryRecordView {
  id: string;
  kind: MemoryKind;
  category: MemoryCategory;
  subject: string;
  project?: string | null;
  content: string;
  source: string;
  provenance: MemoryProvenanceView;
  sensitivity: MemorySensitivity;
  lifecycle: MemoryLifecycle;
  /** Confidence in basis points, from 0 through 1000. */
  confidence: number;
  created_at_unix_ms: number;
  updated_at_unix_ms: number;
  last_used_at_unix_ms?: number | null;
  expires_at_unix_ms?: number | null;
  pinned: boolean;
  revision: number;
}

export interface OwnerMemorySettings {
  memory_enabled: boolean;
  learning_enabled: boolean;
  allow_sensitive_storage: boolean;
  allow_sensitive_recall: boolean;
  allow_external_recall: boolean;
  allow_agent_recall: boolean;
  allow_provider_recall: boolean;
}

export interface AnalyticsSourceView {
  source_id: string;
  provider: string;
  description: string;
  availability: string;
  availability_detail: string;
  expected_lag_ms: number;
}

export interface AnalyticsSnapshotView {
  snapshot_id: string;
  source_id: string;
  metric_id: string;
  metric_name: string;
  unit: string;
  window_start_unix_ms: number;
  window_end_unix_ms: number;
  value?: string | null;
  sample_size?: number | null;
  availability: string;
  availability_detail: string;
  confidence_basis_points: number;
  receipt_verified: boolean;
  fixture: boolean;
  captured_at_unix_ms: number;
}

export interface AnalyticsEvaluationView {
  evaluation_id: string;
  metric_id: string;
  outcome: string;
  outcome_detail: string;
  classification?: string | null;
  current_value?: string | null;
  baseline_value?: string | null;
  relative_delta_basis_points?: number | null;
  confidence_basis_points?: number | null;
  causation: string;
  evaluated_at_unix_ms: number;
}

export interface AnalyticsSummaryView {
  sources: AnalyticsSourceView[];
  snapshots: AnalyticsSnapshotView[];
  evaluations: AnalyticsEvaluationView[];
}

export type ToolRiskLevel = "read_only" | "low" | "medium" | "high" | "critical";

export type ToolApprovalRequirement = "never" | "consequence_based" | "always";

export interface ToolProjectionView {
  tool_id: string;
  /** The worker-facing tool name, e.g. `open_application`. */
  name: string;
  /** The capability server the contract belongs to, used as its category. */
  server: string;
  permission_scope: string;
  risk: ToolRiskLevel;
  approval_requirement: ToolApprovalRequirement;
  available: boolean;
  availability: "available" | "degraded" | "unavailable";
  unavailable_reason?: string | null;
}

export type BriefingDisplayMode = "voice_only" | "guided" | "workspace";

export interface OwnerNavigationSettings {
  show_supporting_apps_automatically: boolean;
  ask_before_opening_apps: boolean;
  briefing_display_mode: BriefingDisplayMode;
}

export type GoalStatus =
  | "queued"
  | "planning"
  | "executing"
  | "verifying"
  | "awaiting_approval"
  | "blocked"
  | "failed"
  | "completed"
  | "cancelled";

export type GoalStepStatus =
  | "pending"
  | "ready"
  | "executing"
  | "verifying"
  | "awaiting_approval"
  | "blocked"
  | "failed"
  | "completed"
  | "cancelled"
  | "interrupted";

export interface GoalStepSummary {
  step_id: string;
  title: string;
  status: GoalStepStatus;
  summary?: string;
  completed_at_unix_ms?: number;
  evidence_ids: string[];
}

export interface GoalBlocker {
  blocker_id: string;
  kind: string;
  summary: string;
  smallest_owner_action?: string;
  created_at_unix_ms: number;
  resolved_at_unix_ms?: number;
}

export type EvidenceBasis = "direct" | "inferred" | "unverified";
export type VerificationStatus = "confirmed" | "unverified" | "rejected";

export interface EvidenceReference {
  evidence_id: string;
  kind: string;
  label: string;
  summary: string;
  verification_status: VerificationStatus;
  basis: EvidenceBasis;
  source: string;
  captured_at_unix_ms: number;
  artifact_reference?: string;
}

export type GoalAction = "pause" | "cancel" | "reprioritize" | "resume";
export type TaskPriority = "critical" | "high" | "normal" | "low" | "background";

export interface GoalExecutionSummary {
  goal_id: string;
  owner_request: string;
  objective: string;
  status: GoalStatus;
  attempts: number;
  max_attempts: number;
  current_step?: GoalStepSummary;
  completed_steps: GoalStepSummary[];
  blockers: GoalBlocker[];
  evidence: EvidenceReference[];
  allowed_actions: GoalAction[];
  priority: TaskPriority;
  created_at_unix_ms: number;
  updated_at_unix_ms: number;
  completed_at_unix_ms?: number;
  revision: number;
}

export type ToolActivityStatus =
  | "running"
  | "verifying"
  | "verified"
  | "failed"
  | "timed_out"
  | "interrupted"
  | "cancelled";

export type ToolActivityOutcome =
  | "succeeded"
  | "failed"
  | "timed_out"
  | "cancelled"
  | "interrupted";

export interface ToolActivityEvidenceLink {
  evidence_id: string;
  criterion_id: string;
  verdict: "verified" | "rejected" | "unverified";
  basis: EvidenceBasis;
  recorded_at_unix_ms: number;
}

export interface ToolActivityView {
  invocation_id: string;
  goal_id: string;
  step_id: string;
  attempt_id: string;
  tool_id: string;
  tool_version: string;
  tool_name: string;
  status: ToolActivityStatus;
  outcome?: ToolActivityOutcome;
  requested_at_unix_ms: number;
  started_at_unix_ms: number;
  completed_at_unix_ms?: number;
  evidence_count: number;
  evidence: ToolActivityEvidenceLink[];
}

export type NarrationKind =
  | "planning"
  | "working"
  | "verifying"
  | "awaiting_approval"
  | "completed"
  | "blocked"
  | "failed"
  | "cancelled";

export interface NarrationView {
  narration_id: string;
  goal_id: string;
  step_id?: string;
  kind: NarrationKind;
  line: string;
  tool_id?: string;
  risk?: ToolRiskLevel;
  approval_gated: boolean;
  evidence_backed: boolean;
  active: boolean;
  at_unix_ms: number;
}

export type SubsystemKind =
  | "runtime"
  | "kernel"
  | "event_system"
  | "provider"
  | "voice"
  | "scheduler"
  | "data_source"
  | "plugin";

export type SubsystemAvailability =
  | { state: "healthy" }
  | { state: "degraded"; reason: string }
  | { state: "offline"; reason: string }
  | { state: "not_integrated"; reason: string }
  | { state: "unknown"; reason: string };

export interface SubsystemStatusView {
  id: string;
  name: string;
  kind: SubsystemKind;
  availability: SubsystemAvailability;
}

export interface SystemStatusView {
  subsystems: SubsystemStatusView[];
  healthy_count: number;
  attention_count: number;
  not_integrated_count: number;
  unknown_count: number;
}

export interface MissionControlSnapshot {
  snapshot_revision: number;
  application_state: ApplicationStateSnapshot;
  runtime_status: string;
  kernel_status: string;
  event_system_status: string;
  event_count: number;
  latest_event_summary: string;
  active_tasks: ActiveTask[];
  pending_approvals: PendingApproval[];
  conversation_log: ConversationEntry[];
  memory: MemorySummary;
  memory_records: MemoryRecordView[];
  memory_settings: OwnerMemorySettings;
  goals: GoalExecutionSummary[];
  recommendations: RecommendationView[];
  recommendation_evaluation: RecommendationEvaluationView;
  recommendation_proactivity: RecommendationProactivity;
  analytics: AnalyticsSummaryView;
  scheduling: SchedulingView;
  agent_executions: AgentExecutionView[];
  tool_activity: ToolActivityView[];
  narration: NarrationView[];
  system_status: SystemStatusView;
  tools: ToolProjectionView[];
  authorizations?: AuthorizationView[];
  all_work_paused?: boolean;
  emergency_shutdown_requested?: boolean;
  owner_settings?: OwnerNavigationSettings;
  [key: string]: unknown;
}

export interface AuthorizationView {
  authorization_id: string;
  goal_id: string;
  tool_ids: string[];
  project_id: string | null;
  revoked: boolean;
}

export interface TauriEvent<T> {
  payload: T;
}

declare global {
  interface Window {
    __TAURI__?: {
      core: {
        invoke<T>(command: string, args?: Record<string, unknown>): Promise<T>;
      };
      event: {
        listen<T>(event: string, handler: (event: TauriEvent<T>) => void): Promise<() => void>;
      };
    };
    /** DEV-only cortex controls for visual work outside the Tauri shell. */
    __EEVEE_DEV__?: {
      setVisualState: (state: EeveeVisualState) => void;
      setAudioLevel: (level: number) => void;
      /**
       * Drives the HUD from a fixture snapshot. The real bridge is unavailable
       * in a plain browser, so this is the only way to review the broadcast
       * surfaces without launching the desktop shell. Never present in a build.
       */
      setSnapshot: (snapshot: MissionControlSnapshot | null) => void;
      /**
       * Drives the ambient HUD the same way. Registered by useAmbientHud,
       * which merges into this object rather than replacing it.
       */
      setAmbientSnapshot?: (snapshot: unknown) => void;
      /**
       * Stages the company map: the crew roster is a polled Tauri command,
       * unreachable from a plain browser, so previews inject jobs here.
       */
      setCrewJobs?: (jobs: import("./crewModel").CrewJob[]) => void;
      /**
       * Clears the "TAURI BRIDGE OFFLINE" fault the hook raises when there is
       * no bridge, so healthy states are reviewable in a plain browser.
       * Registered only when the bridge is genuinely absent.
       */
      clearRuntimeError?: () => void;
      /**
       * Stages today's plan for the Today surface, which is otherwise fed by
       * a runtime command a plain browser cannot answer.
       */
      setTodayPlan?: (plan: import("./todayModel").TodayPlanView | null) => void;
      /** Stages the agenda for the calendar surface and the next-up chip. */
      setCalendarAgenda?: (
        agenda: import("./calendarSurfaceModel").CalendarAgendaView | null,
      ) => void;
      /** Walks the view ladder for visual review in a plain browser. */
      setView?: (
        view:
          | "sentinel"
          | "hub"
          | "today"
          | "calendar"
          | "news"
          | "cortex"
          | "crew"
          | "map"
          | "ops"
          | "memory"
          | "architecture"
          | "workspaces"
          | "settings"
          | "chat"
          | "audio",
      ) => void;
      /** DEV-only: opens floating panels without a live runtime. */
      openWidgets?: (widgets: unknown[]) => void;
      /** Drives one story's reveal — the camera flight and the wall together. */
      revealCoverage?: (widgets: unknown[]) => void;
      /** Raises the map scene for a place query the same way. */
      openMap?: (query: string) => void;
    };
  }
}
