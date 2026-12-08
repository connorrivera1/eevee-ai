import { describe, expect, it } from "vitest";
import {
  PRESENCE_LABELS,
  resolvePresence,
  semanticForRuntimeState,
} from "./presenceModel";
import { EEVEE_VISUAL_STATES } from "./stateVisuals";
import type { MissionControlSnapshot, EeveeVisualState } from "./types";

function snapshot(
  overrides: Partial<MissionControlSnapshot> = {},
): MissionControlSnapshot {
  return {
    runtime_status: "ready",
    kernel_status: "ready",
    event_system_status: "ready",
    pending_approvals: [],
    narration: [],
    ...overrides,
  } as unknown as MissionControlSnapshot;
}

describe("presenceModel", () => {
  it("maps every runtime visual state to a semantic state", () => {
    for (const state of EEVEE_VISUAL_STATES) {
      const semantic = semanticForRuntimeState(state);
      expect(PRESENCE_LABELS[semantic]).toBeTypeOf("string");
    }
  });

  it("collapses the granular execution states onto one working state", () => {
    for (const state of ["dispatching", "monitoring", "assisting"] as const) {
      expect(semanticForRuntimeState(state)).toBe("executing");
    }
    expect(PRESENCE_LABELS.executing).toBe("WORKING");
  });

  it("treats lifecycle-only states as idle rather than inventing activity", () => {
    for (const state of ["dormant", "waking", "greeting", "sleeping"] as const) {
      expect(semanticForRuntimeState(state)).toBe("idle");
    }
  });

  it("reports offline instead of guessing when the bridge is down", () => {
    const reading = resolvePresence({
      snapshot: null,
      state: "idle",
      connected: false,
      recording: false,
    });

    expect(reading.health).toBe("offline");
    expect(reading.label).toBe("OFFLINE");
  });

  it("reports degraded when any runtime subsystem is not ready", () => {
    const reading = resolvePresence({
      snapshot: snapshot({ kernel_status: "degraded" }),
      state: "idle",
      connected: true,
      recording: false,
    });

    expect(reading.health).toBe("degraded");
    expect(reading.semantic).toBe("idle");
  });

  it("lets the live microphone win over the projected state", () => {
    const reading = resolvePresence({
      snapshot: snapshot(),
      state: "thinking",
      connected: true,
      recording: true,
    });

    expect(reading.semantic).toBe("listening");
    expect(reading.label).toBe("LISTENING");
  });

  it("counts pending approvals and blocked work as attention", () => {
    const reading = resolvePresence({
      snapshot: snapshot({
        pending_approvals: [{ id: "approval-1" }, { id: "approval-2" }],
        narration: [
          {
            narration_id: "n-1",
            goal_id: "goal-1",
            kind: "blocked",
            line: "I'm blocked.",
            approval_gated: false,
            evidence_backed: false,
            active: false,
            at_unix_ms: 1,
          },
          {
            narration_id: "n-2",
            goal_id: "goal-2",
            kind: "working",
            line: "I'm working.",
            approval_gated: false,
            evidence_backed: false,
            active: true,
            at_unix_ms: 2,
          },
        ],
      } as unknown as Partial<MissionControlSnapshot>),
      state: "idle",
      connected: true,
      recording: false,
    });

    expect(reading.attention).toBe(3);
    // An outstanding wait must not read as idle: the indicator would be
    // pretending to sleep through something only the owner can clear.
    expect(reading.semantic).toBe("waiting_for_approval");
    expect(reading.label).toBe("NEEDS YOU");
  });

  it("keeps a live runtime state ahead of an outstanding wait", () => {
    const reading = resolvePresence({
      snapshot: snapshot({
        pending_approvals: [{ id: "approval-1" }],
      } as unknown as Partial<MissionControlSnapshot>),
      state: "speaking",
      connected: true,
      recording: false,
    });

    expect(reading.semantic).toBe("speaking");
    expect(reading.attention).toBe(1);
  });

  it("reads blocked when the wait is blocked work rather than an approval", () => {
    const reading = resolvePresence({
      snapshot: snapshot({
        narration: [
          {
            narration_id: "n-1",
            goal_id: "goal-1",
            kind: "blocked",
            line: "I'm blocked.",
            approval_gated: false,
            evidence_backed: false,
            active: false,
            at_unix_ms: 1,
          },
        ],
      } as unknown as Partial<MissionControlSnapshot>),
      state: "idle",
      connected: true,
      recording: false,
    });

    expect(reading.semantic).toBe("blocked");
  });

  it("surfaces approval waits and failures with their own semantics", () => {
    const cases: Array<[EeveeVisualState, string]> = [
      ["awaiting_approval", "NEEDS YOU"],
      ["warning", "BLOCKED"],
      ["error", "ERROR"],
      ["speaking", "SPEAKING"],
      ["thinking", "THINKING"],
    ];

    for (const [state, label] of cases) {
      const reading = resolvePresence({
        snapshot: snapshot(),
        state,
        connected: true,
        recording: false,
      });
      expect(reading.label).toBe(label);
    }
  });
});
