// Pure model for the Sentinel face — the resting view: a monochrome particle
// orb over black with a clock (owner-supplied reel frames, HUD-STATE.md H-D5
// superseding note). No browser APIs; everything is deterministic so the
// static-markup tests and the render path stay reproducible.

import type { PresenceReading } from "./presenceModel";
import type { AmbientHudSnapshot } from "./ambientHud";
import type { MissionControlSnapshot } from "./types";

export interface SentinelParticle {
  /** Percent coordinates in a 0..100 square, orb centered at 50,50. */
  x: number;
  y: number;
  /** Dot radius in the same percent space. */
  r: number;
  opacity: number;
  /** Seconds, staggers the shimmer so the ring never pulses in lockstep. */
  delay: number;
}

/**
 * Deterministic LCG so the constellation is stable across renders and tests.
 * The reel's sleep screen (owner-supplied frame 1) is a sketched circle with
 * a star-field resting *inside* it: dots scatter across the disc — uniform
 * via sqrt-radius — with a thin extra band hugging the ring so the edge
 * reads populated, and only size/brightness vary per dot.
 */
export function sentinelParticles(count = 56, seed = 71): SentinelParticle[] {
  let state = seed >>> 0;
  const next = () => {
    state = (state * 1664525 + 1013904223) >>> 0;
    return state / 4294967296;
  };
  const particles: SentinelParticle[] = [];
  for (let i = 0; i < count; i += 1) {
    const angle = next() * Math.PI * 2;
    // Last quarter of the dots sit in a narrow band just inside the ring.
    const nearRing = i >= Math.floor(count * 0.75);
    const radius = nearRing ? 30 + next() * 4.5 : Math.sqrt(next()) * 31;
    particles.push({
      x: Number((50 + Math.cos(angle) * radius).toFixed(2)),
      y: Number((50 + Math.sin(angle) * radius).toFixed(2)),
      r: Number((0.22 + next() * 0.4).toFixed(2)),
      opacity: Number((0.25 + next() * 0.65).toFixed(2)),
      delay: Number((next() * 4).toFixed(2)),
    });
  }
  return particles;
}

/**
 * The sleep ring itself is drawn, not stamped (reel frame 1): three thin
 * loops whose radius wobbles with two seeded sinusoids plus per-point
 * jitter, so the overlapping strokes read as a hand-sketched circle.
 * Returns closed SVG path strings in the face's 0..100 viewBox.
 */
export function sentinelSketchRing(seed = 29): string[] {
  let state = seed >>> 0;
  const next = () => {
    state = (state * 1664525 + 1013904223) >>> 0;
    return state / 4294967296;
  };
  const paths: string[] = [];
  const STEPS = 64;
  for (let loop = 0; loop < 3; loop += 1) {
    const base = 36 + (loop - 1) * 0.55;
    const phaseA = next() * Math.PI * 2;
    const phaseB = next() * Math.PI * 2;
    const ampA = 0.5 + next() * 0.5;
    const ampB = 0.3 + next() * 0.4;
    const points: string[] = [];
    for (let i = 0; i < STEPS; i += 1) {
      const angle = (i / STEPS) * Math.PI * 2;
      const radius =
        base +
        Math.sin(angle * 2 + phaseA) * ampA +
        Math.sin(angle * 5 + phaseB) * ampB +
        (next() - 0.5) * 0.34;
      const x = (50 + Math.cos(angle) * radius).toFixed(2);
      const y = (50 + Math.sin(angle) * radius).toFixed(2);
      points.push(`${i === 0 ? "M" : "L"}${x} ${y}`);
    }
    paths.push(`${points.join("")}Z`);
  }
  return paths;
}

export interface SentinelFieldMark {
  kind: "tick" | "plus" | "dot";
  x: number;
  y: number;
  /** Ticks only: outward angle in radians. */
  angle: number;
  size: number;
  opacity: number;
}

/**
 * Sparse instrumentation scattered around the awake ring (reel frames 2–3):
 * eight short radial ticks on the intercardinals, a few "+" registration
 * glyphs and stray dots further out. Deterministic; percent space, ring
 * radius 36 at 50,50.
 */
export function sentinelFieldMarks(seed = 47): SentinelFieldMark[] {
  let state = seed >>> 0;
  const next = () => {
    state = (state * 1664525 + 1013904223) >>> 0;
    return state / 4294967296;
  };
  const marks: SentinelFieldMark[] = [];
  for (let i = 0; i < 8; i += 1) {
    const angle = (i / 8) * Math.PI * 2 + Math.PI / 8;
    const radius = 52 + next() * 3;
    marks.push({
      kind: "tick",
      x: Number((50 + Math.cos(angle) * radius).toFixed(2)),
      y: Number((50 + Math.sin(angle) * radius).toFixed(2)),
      angle: Number(angle.toFixed(3)),
      size: Number((2 + next() * 1.4).toFixed(2)),
      opacity: Number((0.2 + next() * 0.3).toFixed(2)),
    });
  }
  for (let i = 0; i < 5; i += 1) {
    const angle = next() * Math.PI * 2;
    const radius = 58 + next() * 26;
    marks.push({
      kind: "plus",
      x: Number((50 + Math.cos(angle) * radius).toFixed(2)),
      y: Number((50 + Math.sin(angle) * radius).toFixed(2)),
      angle: 0,
      size: Number((1.1 + next() * 0.8).toFixed(2)),
      opacity: Number((0.22 + next() * 0.3).toFixed(2)),
    });
  }
  for (let i = 0; i < 9; i += 1) {
    const angle = next() * Math.PI * 2;
    const radius = 46 + next() * 42;
    marks.push({
      kind: "dot",
      x: Number((50 + Math.cos(angle) * radius).toFixed(2)),
      y: Number((50 + Math.sin(angle) * radius).toFixed(2)),
      angle: 0,
      size: Number((0.28 + next() * 0.34).toFixed(2)),
      opacity: Number((0.2 + next() * 0.5).toFixed(2)),
    });
  }
  return marks;
}

// `Date.getDay()` order: 0 is Sunday. Index 1 read "EEVEE" for months, so the
// sleep screen printed "EEVEE 3 AUGUST" on a Monday — one day in seven wrong,
// on the face he leaves up on the desk. The only test used 2026-07-27 as its
// fixture and called it an Eevee; it is a Monday, which this repo's own
// `quietHours.test.ts` states in as many words. The wrong table and the wrong
// fixture agreed with each other, so the test passed.
const WEEKDAYS = [
  "SUNDAY",
  "MONDAY",
  "TUESDAY",
  "WEDNESDAY",
  "THURSDAY",
  "EEVEE",
  "SATURDAY",
];
const MONTHS = [
  "JANUARY",
  "FEBRUARY",
  "MARCH",
  "APRIL",
  "MAY",
  "JUNE",
  "JULY",
  "AUGUST",
  "SEPTEMBER",
  "OCTOBER",
  "NOVEMBER",
  "DECEMBER",
];

/** "WEDNESDAY 30 APRIL" — the reel's caption line, day before month. */
export function formatSentinelDate(nowMs: number): string {
  const date = new Date(nowMs);
  return `${WEEKDAYS[date.getDay()]} ${date.getDate()} ${MONTHS[date.getMonth()]}`;
}

export type SentinelMode = "idle" | "active" | "attention" | "offline";

/**
 * idle      → monochrome constellation (reel frame 1)
 * active    → luminous blue, the "I'm here" confirmation (reel frame 2)
 * attention → something needs the owner (approval/blocked/error); the orb
 *             must not pretend to be sleeping through it
 * offline   → dimmed, with the absence stated in text, never guessed away
 */
export function sentinelMode(reading: PresenceReading): SentinelMode {
  if (reading.health === "offline") return "offline";
  switch (reading.semantic) {
    case "listening":
    case "thinking":
    case "speaking":
    case "executing":
      return "active";
    case "waiting_for_approval":
    case "blocked":
    case "error":
      return "attention";
    default:
      return "idle";
  }
}

export interface HubLine {
  label: string;
  value: string;
  tone: "dim" | "bright" | "attention";
}

export interface HubCluster {
  id: "system" | "signal" | "work" | "horizon";
  title: string;
  lines: HubLine[];
}

function compact(value: string | undefined | null, fallback: string): string {
  return String(value ?? fallback).replaceAll("_", " ").toUpperCase();
}

/**
 * The hub's corner instrumentation. Every line is read from the runtime
 * snapshot or the ambient provider — nothing decorative pretends to be data,
 * and an absent source states its absence.
 */
export function buildHubClusters(
  snapshot: MissionControlSnapshot | null,
  ambient: AmbientHudSnapshot | null,
  nowMs: number,
): HubCluster[] {
  const system: HubLine[] = [];
  const signal: HubLine[] = [];
  const work: HubLine[] = [];
  const horizon: HubLine[] = [];

  if (snapshot === null) {
    system.push({
      label: "RUNTIME",
      value: "NO CONNECTION",
      tone: "attention",
    });
  } else {
    system.push(
      {
        label: "RUNTIME",
        value: compact(snapshot.runtime_status, "unknown"),
        tone: snapshot.runtime_status === "ready" ? "bright" : "attention",
      },
      {
        label: "KERNEL",
        value: compact(snapshot.kernel_status, "unknown"),
        tone: snapshot.kernel_status === "ready" ? "bright" : "attention",
      },
      {
        label: "EVENTS",
        value: `${compact(snapshot.event_system_status, "unknown")} · ${snapshot.event_count ?? 0}`,
        tone: "dim",
      },
    );
    const status = snapshot.system_status;
    if (status) {
      system.push({
        label: "SUBSYSTEMS",
        value: `${status.healthy_count} HEALTHY · ${status.attention_count} ATTENTION`,
        tone: status.attention_count > 0 ? "attention" : "dim",
      });
      const worst = status.subsystems.find(
        (subsystem) =>
          subsystem.availability.state === "degraded" ||
          subsystem.availability.state === "offline",
      );
      if (worst && worst.availability.state !== "healthy") {
        system.push({
          label: compact(worst.name, "subsystem"),
          value: compact(worst.availability.state, "unknown"),
          tone: "attention",
        });
      }
    }
  }

  const marketLive =
    ambient !== null && ambient.market.status.state !== "offline";
  const lead = marketLive ? ambient.market.instruments[0] : undefined;
  if (lead) {
    const sign = lead.change_percent >= 0 ? "+" : "−";
    signal.push({
      label: lead.label,
      value: `${sign}${Math.abs(lead.change_percent).toFixed(2)}%`,
      tone: "bright",
    });
  } else {
    signal.push({ label: "MARKETS", value: "NO FEED", tone: "dim" });
  }
  const headline = ambient?.news.items[0];
  if (headline) {
    signal.push({
      label: headline.source.toUpperCase(),
      value: headline.title,
      tone: "dim",
    });
  } else {
    signal.push({ label: "WIRES", value: "NO FEED", tone: "dim" });
  }
  if (ambient) {
    const age = Math.max(
      0,
      Math.round((nowMs - ambient.generated_at_unix_ms) / 1000),
    );
    signal.push({
      label: "FEED AGE",
      value: age < 120 ? `${age}S` : `${Math.round(age / 60)}M`,
      tone: "dim",
    });
  }

  const goals = snapshot?.goals ?? [];
  const activeGoals = goals.filter(
    (goal) =>
      goal.status === "executing" ||
      goal.status === "planning" ||
      goal.status === "verifying",
  );
  const approvals = snapshot?.pending_approvals ?? [];
  work.push({
    label: "ACTIVE GOALS",
    value: String(activeGoals.length),
    tone: activeGoals.length > 0 ? "bright" : "dim",
  });
  if (activeGoals[0]) {
    work.push({
      label: "CURRENT",
      value: activeGoals[0].objective,
      tone: "bright",
    });
  }
  work.push({
    label: "APPROVALS",
    value:
      approvals.length > 0 ? `${approvals.length} WAITING` : "NONE WAITING",
    tone: approvals.length > 0 ? "attention" : "dim",
  });
  const narration = (snapshot?.narration ?? [])
    .slice()
    .sort(
      (a, b) =>
        Number(b.active) - Number(a.active) || b.at_unix_ms - a.at_unix_ms,
    )[0];
  if (narration) {
    work.push({ label: "LAST ACTION", value: narration.line, tone: "dim" });
  }

  const supervisor = snapshot?.scheduling?.supervisor;
  if (supervisor) {
    horizon.push({
      label: "SCHEDULER",
      value: `${compact(supervisor.status, "unknown")} · ${supervisor.enabled_schedules} SET`,
      tone: supervisor.degraded ? "attention" : "dim",
    });
    if (supervisor.next_wake_at_unix_ms) {
      const minutes = Math.max(
        0,
        Math.round((supervisor.next_wake_at_unix_ms - nowMs) / 60000),
      );
      horizon.push({
        label: "NEXT WAKE",
        value: minutes < 90 ? `T-${minutes}M` : `T-${Math.round(minutes / 60)}H`,
        tone: "dim",
      });
    }
  } else {
    horizon.push({ label: "SCHEDULER", value: "NO DATA", tone: "dim" });
  }
  const tools = snapshot?.tools ?? [];
  if (tools.length > 0) {
    horizon.push({
      label: "TOOLS",
      value: `${tools.filter((tool) => tool.available).length}/${tools.length} READY`,
      tone: "dim",
    });
  }

  return [
    { id: "system", title: "SYSTEM", lines: system },
    { id: "signal", title: "SIGNAL", lines: signal },
    { id: "work", title: "WORK", lines: work },
    { id: "horizon", title: "HORIZON", lines: horizon },
  ];
}
