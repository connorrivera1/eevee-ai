/**
 * Eevee renders itself as a cortex: one region per real subsystem.
 *
 * Nothing here is decorative. Every region is bound to a part of the running
 * system, so a label that reads "HIPPOCAMPUS · 148 neurons · firing 2.4%" is
 * reporting Eevee's actual memory pressure, not animating a mood.
 *
 * Region identity is a twelve-step palette. It started as the owner's
 * 2026-07-30 direction ("add a lot of color to the cortex and side panel.
 * Blue, red, green, purple... mix it up"), which was taken literally as
 * stock Tailwind 600/700 swatches, and then as a twelve-hue amethyst-and-
 * excursions ramp.
 *
 * SUPERSEDED TWICE. First by the Audi × Revolut livery (scarlet + titanium),
 * and then — because that livery is itself retired — by the reference build
 * this whole UI now replicates. Owner report, 2026-08-04: "Cortex still has
 * the old color scheme, please fix." It was the last surface left holding
 * the scarlet after the rest of the app had gone azure, which is exactly the
 * failure mode this file keeps having: it is the one place a palette change
 * has to be made in DATA rather than in a stylesheet, so a sweep of the CSS
 * never reaches it.
 *
 * What survives from every earlier direction is the COUNT: twelve genuinely
 * distinct identities, because the roster label, the row border and the load
 * bar all key off the per-region colour, so collapsing them onto one value
 * would cost a real reading — you could no longer tell which region a row
 * belongs to at a glance.
 *
 * They are distinguished along the two axes the reference actually has: the
 * TITANIUM ladder (graphite → silver → bright → white) and the AZURE band
 * (#4FA8FF → #58AEFF → #6FB6FF → #8FC7FF). Neighbours in the roster
 * deliberately alternate between the two, so adjacent rows never differ by
 * chroma alone.
 *
 * HARD FLOOR: relative luminance >= 0.30, i.e. >= 4.5:1 on the #060606
 * canvas. This is not a nicety. The three.js neuron/glia materials are
 * additive and `aBright` drives ALPHA only, so a dark hue does not render as
 * a dim neuron — it renders as a neuron whose load you cannot read at all.
 * The floor is also why the azure band sits where it does, and why moving
 * off the reds was a relief rather than a constraint. Green carries 0.7152 of
 * the luminance sum, so a saturated RED has almost none of it: pure #FF0000
 * measures 0.213 and the retired Audi scarlet #EE1C25 just 0.190 — both under
 * the floor, which is why every red step had to be lightened toward pink to
 * pass, and why this palette kept producing pink. Blue is not free either
 * (blue contributes only 0.0722), but these four carry enough green to clear
 * it comfortably: #4FA8FF 0.369, #58AEFF 0.392, #6FB6FF 0.436, #8FC7FF 0.539.
 * All four are above the old warm steps they replaced.
 *
 * `color` (CSS) is what the chips, roster rows and load bars draw; `hex` is
 * the same colour for three.js. They used to differ: `hex` was the
 * per-channel complement of `color`, because the grade pass inverted the
 * whole frame to sit the scene on a paper canvas. Black is the canvas now
 * (owner, 2026-08-03), the invert is gone, and the scene renders
 * bright-on-black as it was always built to. Keep the two identical.
 */

/** The Eevee subsystem a cortex region reports on. */
export type CortexSubsystem =
  | "goals"
  | "context"
  | "tools"
  | "routing"
  | "listening"
  | "recommendations"
  | "scheduling"
  | "speech"
  | "memory"
  | "supervision"
  | "runtime"
  | "events";

export interface CortexRegionDefinition {
  id: string;
  /** Short HUD label, always rendered upper case. */
  label: string;
  /** Roster label, kept short enough for the fixed-width column. */
  short: string;
  subsystem: CortexSubsystem;
  /** What this region is actually reporting, in one lowercase phrase. */
  role: string;
  /**
   * CSS colour used by the HUD chips, roster rows and label borders.
   *
   * THE SAME VALUE AS `hex`, and it has to stay that way while there is one
   * theme. Both surfaces are now the same black canvas — the roster panel
   * and the volume the neurons float in — so one value is correct for both,
   * and brightness means prominence on each: CONCEPT is pure white because
   * it matters most, MEDULLA the dimmest grey because it matters least.
   *
   * This pair has been split and re-synced twice and the rule behind it is
   * simple: it is TWO values exactly when the chrome and the scene sit on
   * different grounds. The app went white in August 2026 and this list did
   * not follow, so the whole ladder ran BACKWARDS on the roster — the
   * regions meant to lead were the ones that had gone invisible. Owner,
   * 2026-08-07, pointing at the panel: "the little rectangles… don't match
   * the UI." They were then rewritten as the same ladder inverted, which was
   * right for paper and wrong the moment the app went back to one dark
   * theme (2026-08-10).
   *
   * So: if a second theme is ever reintroduced, split them again. While
   * there is one, move `hex` and let `color` follow it.
   */
  color: string;
  /**
   * The three.js material colour. It lights nodes floating in a dark volume,
   * which is exactly the condition this palette was chosen for — see the
   * luminance floor in the file header, which is a hard constraint here and
   * only a readability nicety on the roster.
   */
  hex: number;
  /** Cluster centre in cortex space. */
  anchor: readonly [number, number, number];
  /** Gaussian spread of the region's neurons around its anchor. */
  spread: number;
  /** Maximum neurons the region can light up. */
  capacity: number;
  /** Neurons lit with no live load at all. */
  baseNeurons: number;
  /** Where the HUD chip sits relative to the projected anchor. */
  side: "left" | "right";
}

export const CORTEX_REGIONS: readonly CortexRegionDefinition[] = [
  {
    id: "prefrontal",
    label: "PREFRONTAL",
    short: "PREFRONTAL",
    subsystem: "goals",
    role: "planning",
    color: "#4FA8FF",
    hex: 0x4FA8FF,
    anchor: [0.16, 0.72, 1.02],
    spread: 0.31,
    capacity: 240,
    baseNeurons: 118,
    side: "right",
  },
  {
    id: "concept",
    label: "CONCEPT LAYER",
    short: "CONCEPT",
    subsystem: "context",
    role: "context",
    color: "#FFFFFF",
    hex: 0xFFFFFF,
    anchor: [-0.62, 0.86, 0.34],
    spread: 0.24,
    capacity: 260,
    baseNeurons: 132,
    side: "left",
  },
  {
    id: "motor",
    label: "MOTOR CORTEX",
    short: "MOTOR",
    subsystem: "tools",
    role: "execution",
    color: "#6FB6FF",
    hex: 0x6FB6FF,
    anchor: [0.66, 0.62, -0.18],
    spread: 0.29,
    capacity: 250,
    baseNeurons: 126,
    side: "right",
  },
  {
    id: "association",
    label: "ASSOCIATION",
    short: "ASSOCIATION",
    subsystem: "routing",
    role: "routing",
    color: "#C6C8CB",
    hex: 0xC6C8CB,
    anchor: [0.06, 0.24, 0.12],
    spread: 0.22,
    capacity: 260,
    baseNeurons: 140,
    side: "right",
  },
  {
    id: "sensory",
    label: "SENSORY CORTEX",
    short: "SENSORY",
    subsystem: "listening",
    role: "signals",
    color: "#9DA1A6",
    hex: 0x9DA1A6,
    anchor: [0.86, 0.06, 0.46],
    spread: 0.29,
    capacity: 240,
    baseNeurons: 116,
    side: "right",
  },
  {
    id: "feature",
    label: "FEATURE LAYER",
    short: "FEATURE",
    subsystem: "recommendations",
    role: "salience",
    color: "#58AEFF",
    hex: 0x58AEFF,
    anchor: [-0.74, 0.02, -0.42],
    spread: 0.24,
    capacity: 250,
    baseNeurons: 122,
    side: "left",
  },
  {
    id: "predictive",
    label: "PREDICTIVE",
    short: "PREDICTIVE",
    subsystem: "scheduling",
    role: "look-ahead",
    color: "#E8EAED",
    hex: 0xE8EAED,
    anchor: [0.52, 0.3, -0.94],
    spread: 0.22,
    capacity: 230,
    baseNeurons: 108,
    side: "right",
  },
  {
    id: "language",
    label: "LANGUAGE",
    short: "LANGUAGE",
    subsystem: "speech",
    role: "narration",
    color: "#AFB3B7",
    hex: 0xAFB3B7,
    anchor: [-1.0, -0.2, 0.5],
    spread: 0.29,
    capacity: 250,
    baseNeurons: 124,
    side: "left",
  },
  {
    id: "hippocampus",
    label: "HIPPOCAMPUS",
    short: "HIPPOCAMPUS",
    subsystem: "memory",
    role: "recall",
    color: "#D8CFCF",
    hex: 0xD8CFCF,
    anchor: [0.6, -0.44, -0.02],
    spread: 0.22,
    capacity: 250,
    baseNeurons: 120,
    side: "right",
  },
  {
    id: "cerebellum",
    label: "CEREBELLUM",
    short: "CEREBELLUM",
    subsystem: "supervision",
    role: "balance",
    color: "#8FC7FF",
    hex: 0x8FC7FF,
    anchor: [-0.34, -0.74, -0.82],
    spread: 0.31,
    capacity: 240,
    baseNeurons: 114,
    side: "left",
  },
  {
    id: "brainstem",
    label: "BRAINSTEM",
    short: "BRAINSTEM",
    subsystem: "runtime",
    role: "runtime",
    color: "#B4BCC4",
    hex: 0xB4BCC4,
    anchor: [0.02, -0.9, 0.16],
    spread: 0.24,
    capacity: 220,
    baseNeurons: 110,
    side: "left",
  },
  {
    id: "medulla",
    label: "MEDULLA",
    short: "MEDULLA",
    subsystem: "events",
    role: "event bus",
    color: "#969A9F",
    hex: 0x969A9F,
    anchor: [-0.1, -1.22, -0.36],
    spread: 0.22,
    capacity: 200,
    baseNeurons: 96,
    side: "left",
  },
];

export const CORTEX_REGION_IDS: readonly string[] = CORTEX_REGIONS.map(
  (region) => region.id,
);

export const CORTEX_REGION_BY_ID: ReadonlyMap<string, CortexRegionDefinition> =
  new Map(CORTEX_REGIONS.map((region) => [region.id, region]));

/** Long-range projections drawn as axon bundles between region centres. */
export const CORTEX_AXONS: readonly (readonly [string, string])[] = [
  ["prefrontal", "concept"],
  ["prefrontal", "motor"],
  ["prefrontal", "association"],
  ["prefrontal", "predictive"],
  ["concept", "association"],
  ["concept", "feature"],
  ["concept", "language"],
  ["motor", "association"],
  ["motor", "sensory"],
  ["association", "sensory"],
  ["association", "hippocampus"],
  ["association", "feature"],
  ["association", "brainstem"],
  ["sensory", "language"],
  ["sensory", "hippocampus"],
  ["feature", "predictive"],
  ["feature", "cerebellum"],
  ["predictive", "hippocampus"],
  ["language", "brainstem"],
  ["hippocampus", "cerebellum"],
  ["hippocampus", "brainstem"],
  ["cerebellum", "medulla"],
  ["brainstem", "medulla"],
  ["brainstem", "cerebellum"],
];

/** One region's live reading, produced from the runtime snapshot. */
export interface CortexRegionSample {
  id: string;
  /** Neurons currently lit — this is the number the HUD prints. */
  neurons: number;
  /** Firing rate as a percentage, 0 through 100. */
  firing: number;
  /** Outgoing connections currently carrying traffic. */
  connections: number;
  /** Normalised load, 0 through 1, driving brightness and pulse speed. */
  load: number;
  /** Short live caption, e.g. "3 in flight" or "idle". */
  detail: string;
  /** True when the subsystem is degraded or has stopped reporting. */
  attention: boolean;
}
