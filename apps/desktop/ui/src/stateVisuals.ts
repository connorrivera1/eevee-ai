import type { EeveeVisualState } from "./types";

export interface StateVisualProfile {
  energy: number;
  motion: number;
  pulse: number;
  /** Primary pulse cadence in cycles per second. */
  cadence: number;
  /** Radial energy travel: negative gathers inward, zero holds, positive radiates. */
  flow: number;
  /** Activity in the core's orbit arcs and moving energy trails. */
  connections: number;
  /** Geometric stability from fractured (0) to coherent (1). */
  coherence: number;
  bloom: number;
  rings: number;
  particles: number;
  /**
   * How far from composed the state is, 0.12 (sleeping) through 1.34 (error).
   *
   * It used to scale the cortex grade pass's chromatic offset. That offset is
   * gone (2026-08-03 — a lens simulation was the wrong metaphor for a lattice
   * cockpit), and the field was deliberately REBOUND rather than deleted: the
   * fourteen values below are an owner-tuned ramp, and the reading they encode
   * survives the change of metaphor intact. It now sets the inner edge of the
   * cortex's hex-cell dissolve — higher distortion pulls the lattice inward, so
   * an unstable state visibly frays closer to its own core. See
   * `cortexScene.ts`, `uDissolve`.
   */
  distortion: number;
  autoRotate: boolean;
  autoSpeed: number;
}

export interface StateAccent {
  primary: number;
  secondary: number;
  css: string;
}

export const EEVEE_VISUAL_STATES: EeveeVisualState[] = [
  "dormant", "waking", "greeting", "idle", "listening", "thinking", "dispatching",
  "monitoring", "speaking", "awaiting_approval", "assisting", "warning", "error", "sleeping",
];

export type CoreSemanticState =
  | "idle"
  | "listening"
  | "thinking"
  | "speaking"
  | "executing"
  | "waiting_for_approval"
  | "blocked"
  | "error";

// The runtime has more granular execution states than the spatial core needs.
// This map keeps the requested product semantics explicit without adding a
// second state machine or changing the existing runtime API.
export const CORE_SEMANTIC_RUNTIME_STATES: Record<
  CoreSemanticState,
  readonly EeveeVisualState[]
> = {
  idle: ["idle"],
  listening: ["listening"],
  thinking: ["thinking"],
  speaking: ["speaking"],
  executing: ["dispatching", "monitoring", "assisting"],
  waiting_for_approval: ["awaiting_approval"],
  blocked: ["warning"],
  error: ["error"],
};

export const STATE_COPY: Record<EeveeVisualState, string> = {
  dormant: "DORMANT",
  waking: "WAKING",
  greeting: "GREETING",
  idle: "SYSTEM READY",
  listening: "LISTENING",
  thinking: "THINKING",
  dispatching: "DISPATCHING",
  monitoring: "MONITORING",
  speaking: "SPEAKING",
  awaiting_approval: "APPROVAL REQUIRED",
  assisting: "ASSISTING",
  warning: "ATTENTION REQUIRED",
  error: "SYSTEM ERROR",
  sleeping: "SLEEPING",
};

export const STATE_DESCRIPTIONS: Record<EeveeVisualState, string> = {
  dormant: "Waiting quietly for you",
  waking: "Bringing every system online",
  greeting: "Good to see you",
  idle: "Ready when you are",
  listening: "Listening closely",
  thinking: "Working through the details",
  dispatching: "Coordinating the right specialists",
  monitoring: "Keeping an eye on every moving part",
  speaking: "Sharing what I found",
  awaiting_approval: "Your decision is needed",
  assisting: "Taking care of it",
  warning: "Something needs your attention",
  error: "I hit a problem and stopped safely",
  sleeping: "Low-power mode",
};

// Eevee's identity is monochrome (owner, 2026-07-30, cortex included).
//
// `css` IS `primary`, spelled for CSS. Both channels light the same object on
// the same black canvas — `primary`/`secondary` go to the WebGL core,
// `css` is written straight into `--accent` by App.tsx — so one value is
// correct for both.
//
// They were two values for exactly as long as the app had a light theme:
// `css` became an INK ladder on 2026-07-30 (more active = darker) while the
// numbers stayed bright for WebGL. The light theme is gone (2026-08-10), and
// the ink ladder went with it — it had been feeding `--accent` a near-black
// on a navy app, so the registration mark on every glass panel, the command
// pulse and two dozen other lit controls were drawing at #292929 on #0a0f17.
// If a second theme ever returns, split them again and say so here.
//
// NO SCARLET. Fault was the livery's second lit value from 2026-08-04
// (attention TITANIUM, fault SCARLET), and before that both were amber, and
// before that two points on one washed-out red ramp. The owner, 2026-08-10,
// looking at the orb: "the orb has red in the middle of it which I don't
// like." The state accent is the only thing that puts a hue inside the orb,
// so it is the thing that had to move.
//
// Fault therefore reads as the LOUDEST step of the titanium ladder rather
// than as a hue — error over awaiting_approval over warning — plus the
// geometry, which is where the real distinction has always lived:
// `sceneKinetics` breaks the error shell apart harder than blocked and drops
// its connection activity, and there is a test pinning exactly that. The
// scarlet is untouched where it is small and informational: `--fault-rgb`
// still inks the failed-job counters, chips and toasts.
//
// `warning` sits a step down from `awaiting_approval` deliberately: needing a
// decision is louder than something merely being off.
export const STATE_ACCENTS: Record<EeveeVisualState, StateAccent> = {
  dormant: { primary: 0x7a7a7a, secondary: 0x434343, css: "#7a7a7a" },
  waking: { primary: 0xf0f0f0, secondary: 0x848484, css: "#f0f0f0" },
  greeting: { primary: 0xfafafa, secondary: 0x898989, css: "#fafafa" },
  idle: { primary: 0xd6d6d6, secondary: 0x767676, css: "#d6d6d6" },
  listening: { primary: 0xf5f5f5, secondary: 0x878787, css: "#f5f5f5" },
  thinking: { primary: 0xe0e0e0, secondary: 0x7b7b7b, css: "#e0e0e0" },
  dispatching: { primary: 0xececec, secondary: 0x828282, css: "#ececec" },
  monitoring: { primary: 0xdadada, secondary: 0x787878, css: "#dadada" },
  speaking: { primary: 0xffffff, secondary: 0x8c8c8c, css: "#ffffff" },
  awaiting_approval: { primary: 0xd6d8db, secondary: 0x8e9296, css: "#d6d8db" },
  assisting: { primary: 0xf2f2f2, secondary: 0x858585, css: "#f2f2f2" },
  warning: { primary: 0xa8abaf, secondary: 0x6e7175, css: "#a8abaf" },
  // was 0xee1c25 / 0xa8141b / "#ee1c25" — the retired scarlet
  error: { primary: 0xf4f6f8, secondary: 0x9aa1a8, css: "#f4f6f8" },
  sleeping: { primary: 0x6e6e6e, secondary: 0x3d3d3d, css: "#6e6e6e" },
};

export const STATE_VISUAL_PROFILES: Record<EeveeVisualState, StateVisualProfile> = {
  dormant: { energy: 0.16, motion: 0.14, pulse: 0.10, cadence: 0.08, flow: 0.02, connections: 0.06, coherence: 0.98, bloom: 0.38, rings: 0.18, particles: 0.22, distortion: 0.20, autoRotate: false, autoSpeed: 0 },
  waking: { energy: 0.70, motion: 0.58, pulse: 0.82, cadence: 0.52, flow: 0.72, connections: 0.68, coherence: 0.90, bloom: 0.86, rings: 0.72, particles: 0.68, distortion: 0.55, autoRotate: true, autoSpeed: 0.45 },
  greeting: { energy: 0.76, motion: 0.52, pulse: 0.90, cadence: 0.38, flow: 0.76, connections: 0.58, coherence: 0.96, bloom: 0.94, rings: 0.62, particles: 0.72, distortion: 0.42, autoRotate: true, autoSpeed: 0.32 },
  idle: { energy: 0.52, motion: 0.42, pulse: 0.45, cadence: 0.16, flow: 0.12, connections: 0.16, coherence: 1.00, bloom: 0.72, rings: 0.52, particles: 0.58, distortion: 0.34, autoRotate: false, autoSpeed: 0 },
  listening: { energy: 0.88, motion: 0.54, pulse: 1.10, cadence: 0.72, flow: -1.00, connections: 0.56, coherence: 0.98, bloom: 1.00, rings: 1.20, particles: 0.82, distortion: 0.38, autoRotate: false, autoSpeed: 0 },
  thinking: { energy: 1.12, motion: 0.88, pulse: 0.72, cadence: 0.48, flow: 0.06, connections: 0.88, coherence: 0.82, bloom: 1.08, rings: 0.94, particles: 0.92, distortion: 0.72, autoRotate: true, autoSpeed: 1.05 },
  dispatching: { energy: 1.34, motion: 1.18, pulse: 1.20, cadence: 1.05, flow: 1.00, connections: 1.36, coherence: 0.72, bloom: 1.20, rings: 1.28, particles: 1.12, distortion: 0.82, autoRotate: true, autoSpeed: 2.15 },
  monitoring: { energy: 0.78, motion: 0.64, pulse: 0.52, cadence: 0.22, flow: 0.42, connections: 0.82, coherence: 0.97, bloom: 0.84, rings: 0.88, particles: 0.78, distortion: 0.40, autoRotate: true, autoSpeed: 0.38 },
  speaking: { energy: 1.02, motion: 0.70, pulse: 1.34, cadence: 0.62, flow: 1.00, connections: 0.72, coherence: 0.94, bloom: 1.08, rings: 0.74, particles: 0.86, distortion: 0.52, autoRotate: false, autoSpeed: 0 },
  awaiting_approval: { energy: 0.92, motion: 0.34, pulse: 0.92, cadence: 0.28, flow: 0.00, connections: 0.12, coherence: 1.00, bloom: 1.05, rings: 1.38, particles: 0.62, distortion: 0.64, autoRotate: false, autoSpeed: 0 },
  assisting: { energy: 1.08, motion: 0.76, pulse: 0.86, cadence: 0.82, flow: 0.90, connections: 1.18, coherence: 0.84, bloom: 1.12, rings: 1.02, particles: 1.02, distortion: 0.62, autoRotate: true, autoSpeed: 0.72 },
  warning: { energy: 0.86, motion: 0.28, pulse: 1.24, cadence: 0.92, flow: -0.18, connections: 0.26, coherence: 0.46, bloom: 1.02, rings: 1.48, particles: 0.52, distortion: 0.92, autoRotate: false, autoSpeed: 0 },
  error: { energy: 0.62, motion: 0.18, pulse: 1.42, cadence: 1.28, flow: 0.00, connections: 0.04, coherence: 0.08, bloom: 0.88, rings: 0.32, particles: 0.36, distortion: 1.34, autoRotate: false, autoSpeed: 0 },
  sleeping: { energy: 0.10, motion: 0.06, pulse: 0.06, cadence: 0.04, flow: 0.01, connections: 0.02, coherence: 1.00, bloom: 0.24, rings: 0.08, particles: 0.12, distortion: 0.12, autoRotate: false, autoSpeed: 0 },
};
