import {
  CORE_SEMANTIC_RUNTIME_STATES,
  type CoreSemanticState,
} from "./stateVisuals";
import type { MissionControlSnapshot, EeveeVisualState } from "./types";

/**
 * How healthy the Runtime itself is, mirroring Mission Control's System Status
 * distinction between healthy, degraded, and offline.
 */
export type PresenceHealth = "healthy" | "degraded" | "offline";

export interface PresenceReading {
  semantic: CoreSemanticState;
  label: string;
  detail: string;
  health: PresenceHealth;
  /** Count of things that cannot move without the owner. */
  attention: number;
}

export const PRESENCE_LABELS: Record<CoreSemanticState, string> = {
  idle: "IDLE",
  listening: "LISTENING",
  thinking: "THINKING",
  speaking: "SPEAKING",
  executing: "WORKING",
  waiting_for_approval: "NEEDS YOU",
  blocked: "BLOCKED",
  error: "ERROR",
};

const PRESENCE_DETAILS: Record<CoreSemanticState, string> = {
  idle: "Ready when you are",
  listening: "Listening",
  thinking: "Working it out",
  speaking: "Speaking",
  executing: "Running your work",
  waiting_for_approval: "Waiting on your decision",
  blocked: "Stopped, needs you",
  error: "Hit a problem and stopped safely",
};

/**
 * Reverse index of the runtime's fourteen granular visual states onto the
 * product's semantic states. Built once from the existing mapping so there is
 * exactly one place the two vocabularies are reconciled.
 */
const SEMANTIC_BY_RUNTIME_STATE = new Map<EeveeVisualState, CoreSemanticState>(
  Object.entries(CORE_SEMANTIC_RUNTIME_STATES).flatMap(
    ([semantic, runtimeStates]) =>
      runtimeStates.map(
        (runtimeState) =>
          [runtimeState, semantic as CoreSemanticState] as const,
      ),
  ),
);

/**
 * States with no semantic equivalent are lifecycle moments rather than work:
 * Eevee is present but not doing anything on the owner's behalf.
 */
export function semanticForRuntimeState(
  state: EeveeVisualState,
): CoreSemanticState {
  return SEMANTIC_BY_RUNTIME_STATE.get(state) ?? "idle";
}

function healthOf(
  snapshot: MissionControlSnapshot | null,
  connected: boolean,
): PresenceHealth {
  if (!connected || snapshot === null) {
    return "offline";
  }
  const statuses = [
    snapshot.runtime_status,
    snapshot.kernel_status,
    snapshot.event_system_status,
  ];
  return statuses.every((status) => status === "ready") ? "healthy" : "degraded";
}

export interface PresenceInput {
  snapshot: MissionControlSnapshot | null;
  state: EeveeVisualState;
  connected: boolean;
  /** True while the microphone is committing transcripts. */
  recording: boolean;
}

/**
 * Resolves the always-visible presence reading.
 *
 * This is derived from the Mission Control projection the Runtime already
 * publishes — it is deliberately not a second state machine. When the bridge is
 * down the indicator says offline rather than guessing at a state.
 */
export function resolvePresence({
  snapshot,
  state,
  connected,
  recording,
}: PresenceInput): PresenceReading {
  const health = healthOf(snapshot, connected);
  const approvals = snapshot?.pending_approvals?.length ?? 0;
  const blocked = (snapshot?.narration ?? []).filter(
    (entry) => entry.kind === "blocked",
  ).length;
  const attention = approvals + blocked;

  if (health === "offline") {
    return {
      semantic: "idle",
      label: "OFFLINE",
      detail: "No runtime connection",
      health,
      attention,
    };
  }

  // The microphone is ground truth for listening: it is a local fact the
  // snapshot cannot observe in time.
  const projected: CoreSemanticState = recording
    ? "listening"
    : semanticForRuntimeState(state);

  /*
   * A wait the owner has to clear is a fact in the snapshot, so the reading
   * must not say "idle" while one is outstanding — the indicator would be
   * pretending to sleep through it. This only fills in for states that carry
   * no semantic of their own (the lifecycle moments that map to idle); a live
   * state the Runtime reported always wins, so this stays a projection rather
   * than a second state machine.
   */
  const semantic: CoreSemanticState =
    projected === "idle" && attention > 0
      ? approvals > 0
        ? "waiting_for_approval"
        : "blocked"
      : projected;

  return {
    semantic,
    label: PRESENCE_LABELS[semantic],
    detail: PRESENCE_DETAILS[semantic],
    health,
    attention,
  };
}
