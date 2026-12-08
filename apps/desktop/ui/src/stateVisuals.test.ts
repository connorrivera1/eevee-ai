import { describe, expect, it } from "vitest";
import {
  CORE_SEMANTIC_RUNTIME_STATES,
  EEVEE_VISUAL_STATES,
  STATE_COPY,
  STATE_VISUAL_PROFILES,
} from "./stateVisuals";

describe("Eevee state visuals", () => {
  it("maps every production state to UI copy and a complete motion profile", () => {
    expect(Object.keys(STATE_COPY).sort()).toEqual([...EEVEE_VISUAL_STATES].sort());
    expect(Object.keys(STATE_VISUAL_PROFILES).sort()).toEqual([...EEVEE_VISUAL_STATES].sort());
    for (const state of EEVEE_VISUAL_STATES) {
      expect(STATE_COPY[state].length).toBeGreaterThan(0);
      expect(Object.values(STATE_VISUAL_PROFILES[state]).every((value) => value !== undefined)).toBe(true);
    }
  });

  it("gives every state a distinct visual signature", () => {
    const signatures = EEVEE_VISUAL_STATES.map((state) => JSON.stringify(STATE_VISUAL_PROFILES[state]));
    expect(new Set(signatures).size).toBe(EEVEE_VISUAL_STATES.length);
  });

  it("makes lifecycle intent visible through relative activity", () => {
    expect(STATE_VISUAL_PROFILES.sleeping.motion).toBeLessThan(STATE_VISUAL_PROFILES.idle.motion);
    expect(STATE_VISUAL_PROFILES.dispatching.motion).toBeGreaterThan(STATE_VISUAL_PROFILES.idle.motion);
    expect(STATE_VISUAL_PROFILES.awaiting_approval.rings).toBeGreaterThan(STATE_VISUAL_PROFILES.idle.rings);
  });

  it("maps the requested core semantics onto existing runtime states", () => {
    expect(CORE_SEMANTIC_RUNTIME_STATES).toEqual({
      idle: ["idle"],
      listening: ["listening"],
      thinking: ["thinking"],
      speaking: ["speaking"],
      executing: ["dispatching", "monitoring", "assisting"],
      waiting_for_approval: ["awaiting_approval"],
      blocked: ["warning"],
      error: ["error"],
    });
  });

  it("distinguishes core semantics through kinetics rather than copy or color", () => {
    const listening = STATE_VISUAL_PROFILES.listening;
    const thinking = STATE_VISUAL_PROFILES.thinking;
    const speaking = STATE_VISUAL_PROFILES.speaking;
    const approval = STATE_VISUAL_PROFILES.awaiting_approval;
    const blocked = STATE_VISUAL_PROFILES.warning;
    const error = STATE_VISUAL_PROFILES.error;

    expect(listening.flow).toBeLessThan(0);
    expect(speaking.flow).toBeGreaterThan(0);
    expect(thinking.connections).toBeGreaterThan(listening.connections);
    expect(approval.flow).toBe(0);
    expect(approval.connections).toBeLessThan(STATE_VISUAL_PROFILES.idle.connections);
    expect(blocked.coherence).toBeLessThan(0.6);
    expect(error.coherence).toBeLessThan(blocked.coherence);
    expect(error.connections).toBeLessThan(blocked.connections);

    for (const state of CORE_SEMANTIC_RUNTIME_STATES.executing) {
      expect(STATE_VISUAL_PROFILES[state].motion).toBeGreaterThan(
        STATE_VISUAL_PROFILES.idle.motion,
      );
      expect(STATE_VISUAL_PROFILES[state].connections).toBeGreaterThan(
        STATE_VISUAL_PROFILES.idle.connections,
      );
    }
  });

  it("keeps kinetic dimensions within their supported ranges", () => {
    for (const state of EEVEE_VISUAL_STATES) {
      const profile = STATE_VISUAL_PROFILES[state];
      expect(profile.cadence, `${state} cadence`).toBeGreaterThanOrEqual(0);
      expect(Math.abs(profile.flow), `${state} flow`).toBeLessThanOrEqual(1);
      expect(profile.connections, `${state} connections`).toBeGreaterThanOrEqual(0);
      expect(profile.connections, `${state} connections`).toBeLessThanOrEqual(1.5);
      expect(profile.coherence, `${state} coherence`).toBeGreaterThanOrEqual(0);
      expect(profile.coherence, `${state} coherence`).toBeLessThanOrEqual(1);
    }
  });
});
