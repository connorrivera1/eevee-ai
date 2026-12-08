import { describe, expect, it } from "vitest";
import type { EeveeVisualState } from "./types";
import {
  EEVEE_VISUAL_STATES,
  STATE_ACCENTS,
  STATE_DESCRIPTIONS,
  STATE_VISUAL_PROFILES,
} from "./stateVisuals";
import {
  advanceFrameBudget,
  sampleCoreKinetics,
  targetFrameRateForState,
} from "./sceneKinetics";

describe("targetFrameRateForState", () => {
  it("renders every interactive application state at 60 FPS", () => {
    for (const state of EEVEE_VISUAL_STATES) {
      if (state === "dormant" || state === "sleeping") continue;
      expect(targetFrameRateForState(state, false), state).toBe(60);
    }
  });

  it("uses a smooth lower-power rate for sleeping and reduced motion", () => {
    expect(targetFrameRateForState("dormant", false)).toBe(30);
    expect(targetFrameRateForState("sleeping", false)).toBe(30);
    expect(targetFrameRateForState("monitoring", true)).toBe(30);
  });
});

describe("advanceFrameBudget", () => {
  function renderedFrames(
    refreshIntervalMs: number,
    targetFrameRate: number,
    ticks: number,
  ) {
    let budgetMs = 0;
    let rendered = 0;
    for (let tick = 0; tick < ticks; tick += 1) {
      const decision = advanceFrameBudget(
        budgetMs,
        refreshIntervalMs,
        targetFrameRate,
      );
      budgetMs = decision.remainingBudgetMs;
      if (decision.render) rendered += 1;
    }
    return rendered;
  }

  it("does not collapse a 60 Hz display to 30 FPS because of timer jitter", () => {
    expect(renderedFrames(16.4, 60, 60)).toBe(60);
  });

  it("delivers the requested rate on high-refresh displays", () => {
    expect(renderedFrames(1000 / 120, 60, 120)).toBe(60);
  });

  it("does not count carried high-refresh residual as elapsed twice", () => {
    let budgetMs = 0;
    let elapsedMs = 0;
    for (let tick = 0; tick < 144; tick += 1) {
      const decision = advanceFrameBudget(budgetMs, 1000 / 144, 60);
      budgetMs = decision.remainingBudgetMs;
      elapsedMs += decision.elapsedMs;
    }

    expect(elapsedMs + budgetMs).toBeCloseTo(1000, 8);
  });

  it("delivers the lower-power 30 FPS cadence on a 60 Hz display", () => {
    expect(renderedFrames(1000 / 60, 30, 60)).toBe(30);
  });

  it("drops whole missed intervals after a stall instead of replaying them", () => {
    const stalled = advanceFrameBudget(0, 50, 60);
    expect(stalled.render).toBe(true);
    expect(stalled.elapsedMs).toBe(50);
    expect(stalled.remainingBudgetMs).toBeCloseTo(0, 8);

    const recovered = advanceFrameBudget(
      stalled.remainingBudgetMs,
      1000 / 60,
      60,
    );
    expect(recovered.render).toBe(true);
    expect(recovered.elapsedMs).toBeCloseTo(1000 / 60, 8);
    expect(recovered.remainingBudgetMs).toBeCloseTo(0, 8);
  });
});

describe("visual state presentation", () => {
  it("defines motion, copy, and a valid two-color palette for every runtime state", () => {
    for (const state of EEVEE_VISUAL_STATES) {
      expect(STATE_VISUAL_PROFILES[state], `${state} motion profile`).toBeDefined();
      expect(STATE_DESCRIPTIONS[state].trim().length, `${state} description`).toBeGreaterThan(0);
      expect(STATE_ACCENTS[state].primary, `${state} primary accent`).toBeGreaterThanOrEqual(0);
      expect(STATE_ACCENTS[state].primary, `${state} primary accent`).toBeLessThanOrEqual(0xffffff);
      expect(STATE_ACCENTS[state].secondary, `${state} secondary accent`).toBeGreaterThanOrEqual(0);
      expect(STATE_ACCENTS[state].secondary, `${state} secondary accent`).toBeLessThanOrEqual(0xffffff);
      expect(STATE_ACCENTS[state].css, `${state} CSS accent`).toMatch(/^#[0-9a-f]{6}$/i);
    }
  });

  // The safety states are the only ones that say anything the plain
  // brightness ladder cannot, and they say it on the livery's own two lit
  // values: fault is SCARLET, attention is TITANIUM. Everything else is
  // strictly neutral grey.
  //
  // Asserted as those properties rather than as literals. This test has now
  // been broken twice by a palette decision it had hard-coded — first as three
  // amber hexes, then as "all three must be chromatic", which stopped being
  // true the day attention moved to silver. What is durable is the pair of
  // readings, not the numbers: red means broken, silver means you are needed,
  // and neither may collapse into the neutral ladder.
  const channels = (css: string) =>
    [1, 3, 5].map((i) => parseInt(css.slice(i, i + 2), 16));
  const chroma = (css: string) => {
    const [r, g, b] = channels(css);
    return Math.max(r, g, b) - Math.min(r, g, b);
  };

  // INVERTED 2026-08-10. This asserted `error` was SCARLET — red-dominant by
  // 80 on both other channels. The owner, looking at the orb: "the orb has
  // red in the middle of it which I don't like." The state accent is the only
  // thing that puts a hue inside the orb, so the scarlet had to go, and a
  // test defending it would have held the app on a rejected design.
  //
  // What replaces it is the reading that survives losing the hue: fault is
  // the LOUDEST safety state, and no state accent carries a hue at all. The
  // scarlet itself is not gone from the app — `--fault-rgb` still inks the
  // failed-job counters and toasts, where it is small and informational.
  it("says fault without a hue, at the top of the safety ladder", () => {
    expect(chroma(STATE_ACCENTS.error.css), "error carries no hue")
      .toBeLessThanOrEqual(8);
    const brightness = (state: EeveeVisualState) =>
      Math.max(...channels(STATE_ACCENTS[state].css));
    expect(brightness("error"), "error outranks awaiting_approval")
      .toBeGreaterThan(brightness("awaiting_approval"));
    expect(brightness("awaiting_approval"), "approval outranks warning")
      .toBeGreaterThan(brightness("warning"));
  });

  // The `css` channel is written straight into `--accent` on a dark app, so a
  // dark value there is a control that cannot be seen. This is the pin that
  // would have caught the ink ladder surviving the light theme's removal.
  it("keeps every accent bright enough to light a control on the dark canvas", () => {
    for (const state of EEVEE_VISUAL_STATES) {
      if (state === "dormant" || state === "sleeping") continue;
      expect(
        Math.max(...channels(STATE_ACCENTS[state].css)),
        `${state} accent brightness`,
      ).toBeGreaterThan(0x90);
    }
  });

  it("says attention in titanium — cool, bright, and never grey", () => {
    for (const state of ["awaiting_approval", "warning"] as EeveeVisualState[]) {
      const [r, g, b] = channels(STATE_ACCENTS[state].css);
      // Brushed metal, not neutral grey: the blue channel leads.
      expect(b, `${state} reads cool`).toBeGreaterThan(r);
      expect(chroma(STATE_ACCENTS[state].css), `${state} is not flat grey`)
        .toBeGreaterThan(0);
      // Bright enough to be an alert rather than chrome.
      expect(g, `${state} is bright`).toBeGreaterThan(0x88);
    }
    // A decision needed is louder than something merely off.
    const [, approval] = channels(STATE_ACCENTS.awaiting_approval.css);
    const [, warning] = channels(STATE_ACCENTS.warning.css);
    expect(approval, "approval outranks warning").toBeGreaterThan(warning);
  });

  it("keeps every other state on the strictly neutral ladder", () => {
    const safety: EeveeVisualState[] = ["awaiting_approval", "warning", "error"];
    for (const state of EEVEE_VISUAL_STATES) {
      if (safety.includes(state)) continue;
      expect(chroma(STATE_ACCENTS[state].css), `${state} chroma`).toBe(0);
    }
  });

  it("moves listening energy inward and speaking energy outward", () => {
    const listening = sampleCoreKinetics("listening", 2, false);
    const speaking = sampleCoreKinetics("speaking", 2, false);

    expect(listening.rippleTravel).toBeLessThan(0);
    expect(speaking.rippleTravel).toBeGreaterThan(0);
  });

  it("holds approval geometry while breaking blocked and error geometry apart", () => {
    const idle = sampleCoreKinetics("idle", 1.37, false);
    const approval = sampleCoreKinetics("awaiting_approval", 1.37, false);
    const blocked = sampleCoreKinetics("warning", 1.37, false);
    const error = sampleCoreKinetics("error", 1.37, false);

    expect(approval.rippleTravel).toBe(0);
    expect(approval.shellScale.x).toBeGreaterThan(idle.shellScale.x);
    expect(approval.shellScale.y).toBeLessThan(idle.shellScale.y);

    const anisotropy = (sample: typeof idle) =>
      Math.max(sample.shellScale.x, sample.shellScale.y, sample.shellScale.z)
      - Math.min(sample.shellScale.x, sample.shellScale.y, sample.shellScale.z);
    expect(anisotropy(blocked)).toBeGreaterThan(anisotropy(idle));
    expect(anisotropy(error)).toBeGreaterThan(anisotropy(blocked));
    expect(error.connectionActivity).toBeLessThan(blocked.connectionActivity);
  });

  it("preserves semantic geometry but freezes travel under reduced motion", () => {
    const approval = sampleCoreKinetics("awaiting_approval", 8, true);
    const error = sampleCoreKinetics("error", 8, true);

    expect(approval.rippleTravel).toBe(0);
    expect(error.rippleTravel).toBe(0);
    expect(approval.shellScale.x).not.toBe(approval.shellScale.y);
    expect(error.shellScale.x).not.toBe(error.shellScale.y);
    expect(approval.pulse).toBe(0.56);
    expect(error.pulse).toBe(0.56);
  });
});
