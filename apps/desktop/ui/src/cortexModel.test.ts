import { describe, expect, it } from "vitest";
import {
  RESTING_SIGNALS,
  meanFiringRate,
  sampleCortexRegions,
  totalActiveNeurons,
} from "./cortexModel";
import { CORTEX_REGIONS } from "./cortexRegions";
import type { MissionControlSnapshot } from "./types";

function snapshotWith(
  patch: Partial<MissionControlSnapshot>,
): MissionControlSnapshot {
  return {
    snapshot_revision: 1,
    application_state: { state: "idle", sequence: 1, reason: "boot" },
    runtime_status: "ready",
    kernel_status: "ready",
    event_system_status: "ready",
    event_count: 0,
    latest_event_summary: "",
    active_tasks: [],
    pending_approvals: [],
    conversation_log: [],
    memory: {
      total_memories: 0,
      verified_procedures: 0,
      pending_corrections: 0,
      unreported_updates: 0,
      recent_incidents: 0,
    },
    memory_records: [],
    memory_settings: {
      memory_enabled: true,
      learning_enabled: true,
      allow_sensitive_storage: false,
      allow_sensitive_recall: false,
      allow_external_recall: false,
      allow_agent_recall: true,
      allow_provider_recall: false,
    },
    goals: [],
    recommendations: [],
    recommendation_evaluation: { status: "insufficient_data" },
    recommendation_proactivity: "chief_of_staff",
    analytics: { sources: [], snapshots: [], evaluations: [] },
    scheduling: {
      supervisor: {
        status: "healthy",
        degraded: false,
        last_tick_at_unix_ms: null,
        next_wake_at_unix_ms: null,
        enabled_schedules: 0,
        queued_jobs: 0,
        awaiting_approval_jobs: 0,
        blocked_jobs: 0,
      },
      schedules: [],
      jobs: [],
      notifications: [],
    },
    agent_executions: [],
    tools: [],
    ...patch,
  } as MissionControlSnapshot;
}

describe("sampleCortexRegions", () => {
  it("reports one reading per declared region, in declaration order", () => {
    const samples = sampleCortexRegions(null);

    expect(samples.map((sample) => sample.id)).toEqual(
      CORTEX_REGIONS.map((region) => region.id),
    );
  });

  it("never lights more neurons than a region can hold, or fewer than its base", () => {
    const busy = sampleCortexRegions(
      snapshotWith({
        event_count: 4000,
        memory_records: Array.from({ length: 400 }, () => ({})) as never,
        goals: Array.from({ length: 40 }, () => ({
          status: "executing",
          evidence: [],
          completed_steps: [],
          blockers: [],
        })) as never,
      }),
    );

    for (const sample of busy) {
      const region = CORTEX_REGIONS.find((entry) => entry.id === sample.id)!;
      expect(sample.neurons, region.id).toBeGreaterThanOrEqual(region.baseNeurons);
      expect(sample.neurons, region.id).toBeLessThanOrEqual(region.capacity);
      expect(sample.firing, region.id).toBeGreaterThanOrEqual(0);
      expect(sample.load, region.id).toBeGreaterThanOrEqual(0);
      expect(sample.load, region.id).toBeLessThanOrEqual(1);
    }
  });

  it("rests at the baseline when nothing is running", () => {
    const resting = sampleCortexRegions(snapshotWith({}), RESTING_SIGNALS);
    const goals = resting.find((sample) => sample.id === "prefrontal")!;
    const memory = resting.find((sample) => sample.id === "hippocampus")!;

    expect(goals.neurons).toBe(
      CORTEX_REGIONS.find((region) => region.id === "prefrontal")!.baseNeurons,
    );
    expect(goals.detail).toBe("no goals queued");
    expect(memory.detail).toBe("no records");
    expect(goals.attention).toBe(false);
  });

  it("raises the memory region when records accumulate", () => {
    const withMemories = sampleCortexRegions(
      snapshotWith({
        memory_records: Array.from({ length: 24 }, () => ({})) as never,
        memory: {
          total_memories: 24,
          verified_procedures: 4,
          pending_corrections: 0,
          unreported_updates: 0,
          recent_incidents: 0,
        },
      }),
    );
    const hippocampus = withMemories.find(
      (sample) => sample.id === "hippocampus",
    )!;

    expect(hippocampus.connections).toBe(24);
    expect(hippocampus.load).toBeGreaterThan(0.5);
    expect(hippocampus.detail).toBe("24 records held");
  });

  it("flags the region whose subsystem needs the owner", () => {
    const degraded = sampleCortexRegions(
      snapshotWith({
        runtime_status: "degraded",
        goals: [
          { status: "blocked", evidence: [], completed_steps: [], blockers: [] },
        ] as never,
        memory: {
          total_memories: 3,
          verified_procedures: 0,
          pending_corrections: 2,
          unreported_updates: 0,
          recent_incidents: 0,
        },
      }),
    );

    expect(degraded.find((sample) => sample.id === "brainstem")!.attention).toBe(true);
    expect(degraded.find((sample) => sample.id === "prefrontal")!.attention).toBe(true);
    expect(degraded.find((sample) => sample.id === "hippocampus")!.attention).toBe(true);
    expect(degraded.find((sample) => sample.id === "concept")!.attention).toBe(false);
  });

  it("opens the sensory region only while the microphone is open", () => {
    const closed = sampleCortexRegions(snapshotWith({}), RESTING_SIGNALS);
    const open = sampleCortexRegions(snapshotWith({}), {
      ...RESTING_SIGNALS,
      recording: true,
      audioLevel: 0.8,
    });

    expect(closed.find((sample) => sample.id === "sensory")!.detail).toBe(
      "microphone closed",
    );
    const listening = open.find((sample) => sample.id === "sensory")!;
    expect(listening.detail).toBe("microphone open");
    expect(listening.load).toBeGreaterThan(
      closed.find((sample) => sample.id === "sensory")!.load,
    );
  });

  it("counts every wired tool contract on the motor region", () => {
    const withTools = sampleCortexRegions(
      snapshotWith({
        tools: [
          { tool_id: "a", available: true },
          { tool_id: "b", available: true },
          { tool_id: "c", available: false },
        ] as never,
      }),
    );
    const motor = withTools.find((sample) => sample.id === "motor")!;

    expect(motor.connections).toBe(3);
    expect(motor.detail).toContain("3 wired");
    expect(motor.attention).toBe(true);
  });
});

describe("cortex headline readings", () => {
  it("totals exactly the neurons the chips print", () => {
    const samples = sampleCortexRegions(null);
    const floor = CORTEX_REGIONS.reduce(
      (sum, region) => sum + region.baseNeurons,
      0,
    );
    const ceiling = CORTEX_REGIONS.reduce(
      (sum, region) => sum + region.capacity,
      0,
    );

    expect(totalActiveNeurons(samples)).toBe(
      samples.reduce((sum, sample) => sum + sample.neurons, 0),
    );
    expect(totalActiveNeurons(samples)).toBeGreaterThanOrEqual(floor);
    expect(totalActiveNeurons(samples)).toBeLessThanOrEqual(ceiling);
  });

  it("reports zero mean firing for an empty cortex", () => {
    expect(meanFiringRate([])).toBe(0);
  });
});
