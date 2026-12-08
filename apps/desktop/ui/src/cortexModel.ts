import {
  CORTEX_REGIONS,
  type CortexRegionDefinition,
  type CortexRegionSample,
} from "./cortexRegions";
import { isTerminalAgentExecution } from "./agentExecutionModel";
import type { MissionControlSnapshot, EeveeVisualState } from "./types";

/**
 * Turns one runtime snapshot into the readings the cortex prints.
 *
 * Every number here traces back to real state. When Eevee has nothing running,
 * the readings fall to the resting baseline rather than inventing activity.
 */

/** Live signals the snapshot does not carry but the interface already knows. */
export interface CortexLiveSignals {
  state: EeveeVisualState;
  /** True while the microphone session is open. */
  recording: boolean;
  /** Assistant voice amplitude, 0 through 1. */
  audioLevel: number;
  /** True while a briefing is narrating. */
  narrating: boolean;
  /** True when the runtime reported an error the owner has not cleared. */
  runtimeFault: boolean;
}

export const RESTING_SIGNALS: CortexLiveSignals = {
  state: "idle",
  recording: false,
  audioLevel: 0,
  narrating: false,
  runtimeFault: false,
};

function clamp01(value: number): number {
  if (!Number.isFinite(value)) return 0;
  return Math.min(1, Math.max(0, value));
}

/** Compresses an unbounded count into 0..1 without ever saturating hard. */
function saturate(count: number, scale: number): number {
  if (!Number.isFinite(count) || count <= 0) return 0;
  return 1 - Math.exp(-count / Math.max(1, scale));
}

function neuronsFor(region: CortexRegionDefinition, load: number): number {
  const span = region.capacity - region.baseNeurons;
  return Math.round(region.baseNeurons + span * clamp01(load));
}

function firingFor(load: number, attention: boolean): number {
  // Resting cortex idles near 0.6%; a saturated subsystem approaches 24%.
  const base = 0.6 + clamp01(load) * 23.4;
  return Math.round((attention ? base * 1.35 : base) * 10) / 10;
}

function plural(count: number, singular: string, pluralForm = `${singular}s`) {
  return `${count} ${count === 1 ? singular : pluralForm}`;
}

interface SubsystemReading {
  load: number;
  connections: number;
  detail: string;
  attention: boolean;
}

/**
 * Reads each Eevee subsystem out of the snapshot. Split from the region
 * mapping so the interpretation of runtime state stays reviewable on its own.
 */
export function readSubsystems(
  snapshot: MissionControlSnapshot | null,
  signals: CortexLiveSignals,
): Record<string, SubsystemReading> {
  const goals = snapshot?.goals ?? [];
  const approvals = snapshot?.pending_approvals ?? [];
  const executions = snapshot?.agent_executions ?? [];
  const memories = snapshot?.memory_records ?? [];
  const recommendations = snapshot?.recommendations ?? [];
  const scheduling = snapshot?.scheduling;
  const analytics = snapshot?.analytics;
  const conversation = snapshot?.conversation_log ?? [];
  const tools = snapshot?.tools ?? [];
  const activeTasks = snapshot?.active_tasks ?? [];

  const activeGoals = goals.filter(
    (goal) =>
      goal.status === "planning"
      || goal.status === "executing"
      || goal.status === "verifying"
      || goal.status === "queued",
  );
  const blockedGoals = goals.filter(
    (goal) => goal.status === "blocked" || goal.status === "failed",
  );
  const runningAgents = executions.filter(
    (execution) => !isTerminalAgentExecution(execution.status),
  );
  const toolCalls = executions.reduce(
    (sum, execution) => sum + execution.tool_calls_used,
    0,
  );
  const unavailableTools = tools.filter((tool) => !tool.available);
  const queuedJobs = scheduling?.supervisor.queued_jobs ?? 0;
  const enabledSchedules = scheduling?.supervisor.enabled_schedules ?? 0;
  const schedulerDegraded = scheduling?.supervisor.degraded === true;
  const pendingCorrections = snapshot?.memory.pending_corrections ?? 0;
  const runtimeReady = (snapshot?.runtime_status ?? "").toLowerCase() === "ready";
  const kernelReady = (snapshot?.kernel_status ?? "").toLowerCase() === "ready";
  const eventCount = snapshot?.event_count ?? 0;
  const staleAnalytics = (analytics?.snapshots ?? []).filter(
    (entry) => entry.availability !== "available",
  ).length;

  return {
    goals: {
      load: Math.max(
        saturate(activeGoals.length, 2.4),
        signals.state === "thinking" ? 0.62 : 0,
      ),
      connections: activeGoals.length + approvals.length,
      detail: activeGoals.length
        ? `${plural(activeGoals.length, "goal")} in flight`
        : goals.length
          ? `${plural(goals.length, "goal")} settled`
          : "no goals queued",
      attention: blockedGoals.length > 0,
    },
    context: {
      load: Math.max(
        saturate(conversation.length, 14),
        signals.state === "thinking" ? 0.5 : 0.12,
      ),
      connections: conversation.length,
      detail: conversation.length
        ? `${plural(conversation.length, "turn")} held`
        : "fresh session",
      attention: false,
    },
    tools: {
      load: Math.max(
        saturate(toolCalls, 12),
        saturate(runningAgents.length, 2) * 0.8,
      ),
      connections: tools.length,
      detail: `${tools.length || 0} wired · ${toolCalls} call${toolCalls === 1 ? "" : "s"}`,
      attention: unavailableTools.length > 0,
    },
    routing: {
      load: Math.max(
        saturate(runningAgents.length + activeTasks.length, 2.2),
        signals.state === "dispatching" ? 0.85 : 0,
      ),
      connections: runningAgents.length + activeTasks.length,
      detail: runningAgents.length
        ? `${plural(runningAgents.length, "task")} dispatched`
        : "router idle",
      attention: approvals.length > 0,
    },
    listening: {
      load: signals.recording ? Math.max(0.55, signals.audioLevel) : 0.08,
      connections: signals.recording ? 1 : 0,
      detail: signals.recording ? "microphone open" : "microphone closed",
      attention: false,
    },
    recommendations: {
      load: saturate(recommendations.length, 3),
      connections: recommendations.length,
      detail: recommendations.length
        ? `${plural(recommendations.length, "signal")} ranked`
        : "nothing surfaced",
      attention: false,
    },
    scheduling: {
      load: Math.max(saturate(queuedJobs, 3), saturate(enabledSchedules, 4) * 0.6),
      connections: enabledSchedules,
      detail: enabledSchedules
        ? `${enabledSchedules} armed · ${queuedJobs} queued`
        : "nothing scheduled",
      attention: schedulerDegraded || (scheduling?.supervisor.blocked_jobs ?? 0) > 0,
    },
    speech: {
      load: signals.narrating || signals.state === "speaking"
        ? Math.max(0.6, signals.audioLevel)
        : 0.06,
      connections: signals.narrating ? 1 : 0,
      detail:
        signals.narrating || signals.state === "speaking"
          ? "voice streaming"
          : "voice ready",
      attention: false,
    },
    memory: {
      load: saturate(memories.length, 18),
      connections: memories.length,
      detail: memories.length
        ? `${plural(memories.length, "record")} held`
        : "no records",
      attention: pendingCorrections > 0,
    },
    supervision: {
      load: Math.max(
        saturate(analytics?.snapshots.length ?? 0, 6),
        saturate(analytics?.evaluations.length ?? 0, 4),
      ),
      connections: analytics?.sources.length ?? 0,
      detail: analytics?.sources.length
        ? `${plural(analytics.sources.length, "source")} watched`
        : "no metrics wired",
      attention: staleAnalytics > 0,
    },
    runtime: {
      load: runtimeReady && kernelReady ? 0.42 : 0.85,
      connections: runtimeReady ? 1 : 0,
      detail: `${(snapshot?.runtime_status ?? "boot").replaceAll("_", " ")} · kernel ${(
        snapshot?.kernel_status ?? "wait"
      ).replaceAll("_", " ")}`,
      attention: signals.runtimeFault || !runtimeReady || !kernelReady,
    },
    events: {
      load: saturate(eventCount, 40),
      connections: eventCount,
      detail: `${plural(eventCount, "event")} logged`,
      attention: (snapshot?.event_system_status ?? "ready").toLowerCase() !== "ready",
    },
  };
}

/** Produces one reading per cortex region, in declaration order. */
export function sampleCortexRegions(
  snapshot: MissionControlSnapshot | null,
  signals: CortexLiveSignals = RESTING_SIGNALS,
): CortexRegionSample[] {
  const subsystems = readSubsystems(snapshot, signals);
  return CORTEX_REGIONS.map((region) => {
    const reading = subsystems[region.subsystem] ?? {
      load: 0,
      connections: 0,
      detail: "standby",
      attention: false,
    };
    const load = clamp01(reading.load);
    return {
      id: region.id,
      neurons: neuronsFor(region, load),
      firing: firingFor(load, reading.attention),
      connections: Math.max(0, Math.round(reading.connections)),
      load,
      detail: reading.detail,
      attention: reading.attention,
    } satisfies CortexRegionSample;
  });
}

/** The single headline number the HUD prints beside the cortex. */
export function totalActiveNeurons(samples: readonly CortexRegionSample[]): number {
  return samples.reduce((sum, sample) => sum + sample.neurons, 0);
}

/** Mean firing rate across the cortex, rounded for display. */
export function meanFiringRate(samples: readonly CortexRegionSample[]): number {
  if (samples.length === 0) return 0;
  const total = samples.reduce((sum, sample) => sum + sample.firing, 0);
  return Math.round((total / samples.length) * 10) / 10;
}
