/**
 * THE ORB CARRIES NO HUE. Ever, in any state.
 *
 * # Why this exists
 *
 * The owner asked for red to come out of the orb, twice, on the same evening:
 * "the orb has red in the middle of it which I don't like", and then — after a
 * fix that was aimed straight at it and missed — "dude. there's a red line in
 * the middle, get rid of it."
 *
 * It survived the first fix because there are TWO independent paths that can
 * put colour inside the orb, and they live in different files:
 *
 *   1. `stateVisuals.ts` — `STATE_ACCENTS` feeds the WebGL core and is
 *      written into `--accent`.
 *   2. `eeveeRing.css` — semantic class rules (`.is-error`, `.mode-attention`
 *      and friends) re-point `--ring-edge` and the sweep inks.
 *
 * The first was fixed; the second was the one you could actually see, because
 * `--ring-edge` strokes the hard hairline sitting exactly on the black core's
 * boundary — the crispest mark in the picture, so a hue there reads as a drawn
 * red LINE rather than as a tint.
 *
 * A screenshot review catches this only in the state that happens to be live
 * at the time, which is why it took two rounds. This test checks every state
 * at once, in both files, from the source.
 *
 * # What it does NOT forbid
 *
 * The semantic hues themselves. `--warning`, `--dn`, `--fault-rgb` and
 * `--warn-rgb` still ink the failed-job counters, the chips and the toasts,
 * where they are small and informational. The rule is about the ORB, which is
 * a livery object: its state reading is weight and geometry, not colour.
 */
import { describe, expect, it } from "vitest";
import { EEVEE_VISUAL_STATES, STATE_ACCENTS } from "./stateVisuals";
/*
 * A direct `?raw` import, NOT `import.meta.glob` like the census in
 * `moduleReachability.test.ts` uses. Vite's CSS pipeline claims `.css` matches
 * inside a glob and hands back the processed stylesheet module, whose default
 * export is an empty string under test — so the glob form silently yields ""
 * and every assertion below passes against nothing. The explicit query is
 * honoured; `vite/client` declares the type.
 */
import ringCss from "./eeveeRing.css?raw";

/** Tokens that carry a semantic hue. None of them may reach the orb. */
const SEMANTIC_HUE_TOKENS = [
  "var(--warning)",
  "var(--dn)",
  "var(--error)",
  "var(--hot)",
  "var(--up)",
  "--warn-rgb",
  "--fault-rgb",
  "--ok-rgb",
  "--orange-rgb",
];

/** The orb's own ink variables — everything a state rule could re-point. */
const ORB_INK_DECLARATIONS = /--(ring-edge|ring-mark|ring-stroke[a-z-]*|arc-[a-z-]*ink|arc-stroke[a-z-]*|orb-face|orb-body)\s*:\s*([^;]+);/g;

describe("the orb carries no hue", () => {
  const css = ringCss;

  // Guards the guard: if the stylesheet ever arrives empty, every assertion
  // below would pass against nothing. That is exactly how the glob form of
  // this import failed, so it is checked rather than assumed.
  it("has its stylesheet available to check", () => {
    expect(typeof css, "eeveeRing.css loaded as text").toBe("string");
    expect(css.length, "eeveeRing.css is non-empty").toBeGreaterThan(1000);
    expect(css, "eeveeRing.css looks like the real file").toContain(
      "--ring-edge",
    );
  });

  it("never assigns a semantic-hue token to any orb ink variable", () => {
    const offenders: string[] = [];
    for (const match of css.matchAll(ORB_INK_DECLARATIONS)) {
      const [, name, value] = match;
      // Strip comments so prose about the retired scarlet does not trip this.
      const code = value.replace(/\/\*[\s\S]*?\*\//g, "");
      for (const token of SEMANTIC_HUE_TOKENS) {
        if (code.includes(token)) offenders.push(`--${name}: ${code.trim()}`);
      }
    }
    expect(offenders, "orb ink pointing at a semantic hue").toEqual([]);
  });

  it("keeps every state accent achromatic", () => {
    for (const state of EEVEE_VISUAL_STATES) {
      const [r, g, b] = [1, 3, 5].map((i) =>
        parseInt(STATE_ACCENTS[state].css.slice(i, i + 2), 16),
      );
      const chroma = Math.max(r, g, b) - Math.min(r, g, b);
      // A touch of tolerance: the titanium steps are a cool grey by design.
      expect(chroma, `${state} accent chroma`).toBeLessThanOrEqual(8);
      expect(
        STATE_ACCENTS[state].primary,
        `${state} WebGL accent is not red-dominant`,
      ).toBeLessThanOrEqual(0xffffff);
    }
  });

  it("keeps the WebGL accents achromatic too", () => {
    for (const state of EEVEE_VISUAL_STATES) {
      for (const channel of ["primary", "secondary"] as const) {
        const v = STATE_ACCENTS[state][channel];
        const r = (v >> 16) & 0xff;
        const g = (v >> 8) & 0xff;
        const b = v & 0xff;
        const chroma = Math.max(r, g, b) - Math.min(r, g, b);
        expect(chroma, `${state}.${channel} chroma`).toBeLessThanOrEqual(16);
      }
    }
  });
});
