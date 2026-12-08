import type { EeveeVisualState } from "./types";
import { STATE_VISUAL_PROFILES } from "./stateVisuals";

/**
 * The non-colour motion language shared by every Eevee scene. Keeping these
 * pure means the spatial semantics — listening gathers inward, approval holds,
 * failure loses coherence — stay testable without a WebGL context.
 */

const FRAME_TOLERANCE_MS = 0.75;
const MAX_ANIMATION_DELTA_MS = 50;

export function targetFrameRateForState(
  state: EeveeVisualState,
  reducedMotion: boolean,
): number {
  if (reducedMotion || state === "dormant" || state === "sleeping") return 30;
  return 60;
}

export interface FrameBudgetDecision {
  render: boolean;
  elapsedMs: number;
  remainingBudgetMs: number;
}

export function advanceFrameBudget(
  accumulatedMs: number,
  deltaMs: number,
  targetFrameRate: number,
): FrameBudgetDecision {
  const frameIntervalMs = 1000 / targetFrameRate;
  const budgetMs = Math.min(
    MAX_ANIMATION_DELTA_MS,
    Math.max(0, accumulatedMs) + Math.max(0, deltaMs),
  );
  if (budgetMs + FRAME_TOLERANCE_MS < frameIntervalMs) {
    return {
      render: false,
      elapsedMs: 0,
      remainingBudgetMs: budgetMs,
    };
  }
  // A requestAnimationFrame tick can only produce one painted frame. Keep
  // sub-frame timing error, but discard whole missed intervals so a stall
  // cannot make every later frame advance the scene two or three times.
  // Counting intervals with the same tolerance used to decide the render keeps
  // an exact multiple (50 ms at 60 FPS) from leaving a phantom frame behind.
  const wholeIntervals = Math.floor(
    (budgetMs + FRAME_TOLERANCE_MS) / frameIntervalMs,
  );
  const remainingBudgetMs = Math.max(
    0,
    budgetMs - wholeIntervals * frameIntervalMs,
  );
  return {
    render: true,
    // The remainder already represents wall time that was not consumed by
    // this render. Reporting it as elapsed as well makes high-refresh displays
    // run the scene clock faster than real time.
    elapsedMs: budgetMs - remainingBudgetMs,
    remainingBudgetMs,
  };
}

export interface CoreKineticSample {
  /** Normalized semantic pulse strength. */
  pulse: number;
  /** Signed radial travel used by energy ripples. */
  rippleTravel: number;
  /** Effective activity in axon bundles and travelling spikes. */
  connectionActivity: number;
  /** Per-axis mass scale used to communicate held or fractured geometry. */
  shellScale: {
    x: number;
    y: number;
    z: number;
  };
}

/**
 * Samples the non-color semantics of a runtime state. Keeping this pure makes
 * the spatial language testable without constructing a WebGL renderer.
 */
export function sampleCoreKinetics(
  state: EeveeVisualState,
  elapsedSeconds: number,
  reducedMotion: boolean,
): CoreKineticSample {
  const profile = STATE_VISUAL_PROFILES[state];
  const time = Number.isFinite(elapsedSeconds) ? Math.max(0, elapsedSeconds) : 0;
  const pulseClock = time * Math.PI * 2 * profile.cadence;
  const coherenceLoss = 1 - profile.coherence;
  const held = Math.abs(profile.flow) < 0.01 && profile.rings > 1;

  let pulse: number;
  if (reducedMotion) {
    pulse = 0.56;
  } else if (profile.coherence < 0.2) {
    // A failed core flashes sharply instead of breathing like a healthy one.
    pulse = 0.12 + Math.pow(Math.max(0, Math.sin(pulseClock)), 12) * 0.88;
  } else if (held) {
    // Approval uses a restrained double beat while its radial flow is paused.
    const firstBeat = Math.pow(Math.max(0, Math.sin(pulseClock)), 8);
    const secondBeat = Math.pow(Math.max(0, Math.sin(pulseClock - 0.72)), 10) * 0.68;
    pulse = 0.22 + Math.max(firstBeat, secondBeat) * 0.78;
  } else {
    pulse = (Math.sin(pulseClock) + 1) * 0.5;
  }

  const fractureX = reducedMotion
    ? 0.28
    : Math.sin(time * (5.8 + profile.cadence * 2.4) + 0.3);
  const fractureY = reducedMotion
    ? -0.18
    : Math.cos(time * (4.6 + profile.cadence * 1.7) + 1.1);
  const holdCompression = held ? 0.035 : 0;
  const intake = reducedMotion
    ? 0
    : Math.max(0, -profile.flow) * (pulse - 0.5) * 0.02;

  const rippleRate =
    Math.abs(profile.flow) < 0.01
      ? 0
      : 0.045 + Math.abs(profile.flow) * 0.07 + profile.cadence * 0.018;

  return {
    pulse,
    rippleTravel: reducedMotion ? 0 : time * rippleRate * Math.sign(profile.flow),
    connectionActivity: Math.min(
      1.5,
      Math.max(0, profile.connections * (0.5 + profile.coherence * 0.5)),
    ),
    shellScale: {
      x: 1 + holdCompression + coherenceLoss * (0.044 + fractureX * 0.012) - intake,
      y:
        1
        - holdCompression * 1.4
        - coherenceLoss * (0.038 + fractureY * 0.01)
        - intake,
      z:
        1
        + holdCompression * 0.5
        + (fractureY - fractureX) * coherenceLoss * 0.008
        - intake,
    },
  };
}
