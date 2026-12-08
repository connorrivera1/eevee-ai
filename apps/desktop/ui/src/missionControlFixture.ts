// Fixture builder for the DEV preview flow ONLY (driven through
// `window.__EEVEE_DEV__.setSnapshot` in a plain browser, where no Tauri
// bridge exists). Same contract as `ambientHudFixture`: every value is
// obviously fictional, and nothing here may ever ship as a default or stand
// in for live data in a real render path.
import type { MissionControlSnapshot } from "./types";
import { DEFAULT_OWNER_MEMORY_SETTINGS } from "./memoryModel";

const FIXTURE_NOW_UNIX_MS = 1_750_000_000_000;

export function buildMissionControlFixture(
  overrides: Partial<MissionControlSnapshot> = {},
): MissionControlSnapshot {
  const now = FIXTURE_NOW_UNIX_MS;
  return {
    snapshot_revision: 42,
    application_state: { state: "idle", sequence: 7, reason: "fixture" },
    runtime_status: "ready",
    kernel_status: "ready",
    event_system_status: "ready",
    event_count: 1284,
    latest_event_summary: "Fixture sweep finished clean",
    active_tasks: [
      {
        id: "fixture-task-1",
        title: "Fixture repository sweep",
        status: "running",
        current_step: "Reading fixture crate",
      },
    ],
    pending_approvals: [],
    conversation_log: [
      {
        id: "fixture-c1",
        speaker: "owner",
        message: "Where do the fixture indices stand?",
        entry_type: "user",
      },
      {
        id: "fixture-c2",
        speaker: "eevee",
        message:
          "Mixed. The fixture index is up four tenths; the fixture average is off a point.",
        entry_type: "assistant",
      },
    ],
    memory: {
      total_memories: 214,
      verified_procedures: 31,
      pending_corrections: 0,
      unreported_updates: 2,
      recent_incidents: 0,
    },
    memory_records: [],
    memory_settings: DEFAULT_OWNER_MEMORY_SETTINGS,
    goals: [],
    recommendations: [],
    recommendation_evaluation: {
      status: "no_meaningful_recommendation",
      evaluated_at_unix_ms: now - 120_000,
    },
    recommendation_proactivity: "chief_of_staff",
    analytics: { sources: [], snapshots: [], evaluations: [] },
    scheduling: {
      supervisor: {
        status: "running",
        degraded: false,
        last_tick_at_unix_ms: now - 1_000,
        next_wake_at_unix_ms: now + 60_000,
        enabled_schedules: 1,
        queued_jobs: 0,
        awaiting_approval_jobs: 0,
        blocked_jobs: 0,
      },
      schedules: [],
      jobs: [],
      notifications: [],
    },
    agent_executions: [],
    tool_activity: [],
    narration: [
      {
        narration_id: "fixture-n1",
        goal_id: "fixture-goal-1",
        kind: "working",
        line: "Fixture feeds refreshed.",
        approval_gated: false,
        evidence_backed: true,
        active: true,
        created_at_unix_ms: now - 8_000,
      },
    ],
    system_status: {
      subsystems: [],
      healthy_count: 6,
      attention_count: 0,
      not_integrated_count: 0,
      unknown_count: 0,
    },
    tools: [],
    ...overrides,
  } as MissionControlSnapshot;
}
