import { useEffect, useRef } from "react";

/**
 * THE PLEXUS CORE — the crew map's centre (owner, 2026-08-06 night:
 * "Imagine like a really animated 3d ball with lines connecting the dots,
 * but make it more advanced than that").
 *
 * A genuine 3D network ball: two concentric point shells rotating about a
 * tilted axis, every point joined to its near neighbours by lines whose
 * opacity carries depth, with a slow light band sweeping the sphere so the
 * structure reads as lit rather than drawn. Each point also drifts a few
 * degrees around its home position, so edges stretch and relax — the ball
 * is a living network, not a spinning decal.
 *
 * Canvas 2D, one composited layer, 30fps, DPR-aware. Deterministic seed:
 * the crew page must come up identical on every open. Reduced motion gets
 * one static, fully-drawn frame.
 */

const SEED = 20260807;
const OUTER_POINTS = 148;
const INNER_POINTS = 64;
/** Neighbour threshold as an angle on the unit sphere (outer shell). */
const LINK_ARC = 0.42;
const FRAME_MS = 1000 / 30;
/** One full revolution, seconds. Slow — an instrument, not a loader. */
const PERIOD_S = 46;

interface P3 {
  x: number;
  y: number;
  z: number;
  /** Drift phase/rate/amplitude for the living wobble. */
  phase: number;
  rate: number;
  amp: number;
  shell: number; // 1 = outer, inner < 1
}

function build(): { points: P3[]; links: [number, number][] } {
  let state = SEED;
  const rand = () => {
    state = (state * 1103515245 + 12345) & 0x7fffffff;
    return state / 0x7fffffff;
  };
  const points: P3[] = [];
  const shell = (count: number, radius: number) => {
    // Fibonacci sphere with a little jitter: even coverage, no visible spiral.
    const golden = Math.PI * (3 - Math.sqrt(5));
    for (let index = 0; index < count; index += 1) {
      const y = 1 - (index / (count - 1)) * 2;
      const r = Math.sqrt(Math.max(0, 1 - y * y));
      const theta = golden * index + rand() * 0.35;
      points.push({
        x: Math.cos(theta) * r * radius,
        y: y * radius,
        z: Math.sin(theta) * r * radius,
        phase: rand() * Math.PI * 2,
        // Wide rate spread and small amplitude: near-equal rates used to
        // beat in phase every couple of minutes — edges bunched, alpha
        // stacked, and the ball periodically went dark and bold (owner,
        // 2026-08-07: "it gets darker, the lines get bolder"). Decorrelate
        // and quieten so no alignment can pile up.
        rate: 0.22 + rand() * 1.5,
        amp: 0.012 + rand() * 0.024,
        shell: radius,
      });
    }
  };
  shell(OUTER_POINTS, 1);
  shell(INNER_POINTS, 0.55);

  // Precomputed neighbour pairs from the rest geometry. Outer links to
  // outer, inner to inner, plus sparse spokes outer→inner so the shells
  // read as one organism.
  const links: [number, number][] = [];
  for (let a = 0; a < points.length; a += 1) {
    for (let b = a + 1; b < points.length; b += 1) {
      const pa = points[a];
      const pb = points[b];
      const dot =
        (pa.x * pb.x + pa.y * pb.y + pa.z * pb.z) / (pa.shell * pb.shell);
      const arc = Math.acos(Math.min(1, Math.max(-1, dot)));
      const sameShell = pa.shell === pb.shell;
      if (sameShell && arc < LINK_ARC * (pa.shell === 1 ? 1 : 1.5)) {
        links.push([a, b]);
      } else if (!sameShell && arc < 0.16) {
        links.push([a, b]);
      }
    }
  }
  return { points, links };
}

const GEOMETRY = build();

export default function CrewCore() {
  const canvasRef = useRef<HTMLCanvasElement | null>(null);

  useEffect(() => {
    const canvas = canvasRef.current;
    if (canvas === null) return;
    const context = canvas.getContext("2d");
    if (context === null) return;

    const reduced = window.matchMedia("(prefers-reduced-motion: reduce)").matches;
    let raf = 0;
    let last = 0;

    const draw = (nowMs: number) => {
      if (!reduced) raf = requestAnimationFrame(draw);
      if (nowMs - last < FRAME_MS) return;
      last = nowMs;

      const rect = canvas.getBoundingClientRect();
      const dpr = window.devicePixelRatio || 1;
      const w = Math.round(rect.width * dpr);
      const h = Math.round(rect.height * dpr);
      if (canvas.width !== w || canvas.height !== h) {
        canvas.width = w;
        canvas.height = h;
      }
      const size = Math.min(w, h);
      const R = size * 0.44;
      const cx = w / 2;
      const cy = h / 2;
      const t = nowMs / 1000;
      const spin = (t / PERIOD_S) * Math.PI * 2;
      // Tilted axis: yaw with time, constant pitch, like a globe on a desk.
      const pitch = 0.42;
      const cosP = Math.cos(pitch);
      const sinP = Math.sin(pitch);
      const cosY = Math.cos(spin);
      const sinY = Math.sin(spin);
      // The sweeping light band's current longitude.
      const bandAt = (t / 9) % (Math.PI * 2);

      context.clearRect(0, 0, w, h);

      /*
       * The plexus reads its ink off the theme, once a frame.
       *
       * A 2D canvas cannot use a custom property in `strokeStyle`, so this
       * globe was two hardcoded blues and a white — which meant it could not
       * follow the app anywhere: it stayed blue through the monochrome pass
       * and, more to the point, it stayed a DARK blue during the night watch,
       * on a black canvas, where it had been very close to invisible since
       * the night scopes landed.
       *
       * `--m255` is the ink pole of the ladder in `styles.css` — "0 0 0" on
       * paper, "255 255 255" at night — so resolving it here is the same
       * mechanism every stylesheet rule uses, with no theme branch to keep
       * in sync. Read once per frame rather than per link: this runs inside
       * a ~30fps loop over a few hundred segments, and `getComputedStyle` is
       * a layout read.
       */
      const ink =
        getComputedStyle(canvas).getPropertyValue("--m255").trim() || "0 0 0";

      const projected = GEOMETRY.points.map((p) => {
        // Living drift: each point breathes around its rest position.
        const wob = 1 + Math.sin(t * p.rate + p.phase) * p.amp;
        const x0 = p.x * wob;
        const y0 = p.y * wob;
        const z0 = p.z * wob;
        // Yaw about Y, then pitch about X.
        const x1 = x0 * cosY + z0 * sinY;
        const z1 = -x0 * sinY + z0 * cosY;
        const y1 = y0 * cosP - z1 * sinP;
        const z2 = y0 * sinP + z1 * cosP;
        // Light band: brightness by longitude proximity to the band.
        const lon = Math.atan2(z0, x0);
        let bandDelta = Math.abs(lon - bandAt);
        if (bandDelta > Math.PI) bandDelta = Math.PI * 2 - bandDelta;
        const band = Math.max(0, 1 - bandDelta / 0.9);
        return {
          sx: cx + x1 * R,
          sy: cy + y1 * R,
          depth: (z2 + 1.15) / 2.3, // 0 far … 1 near
          band,
          shell: p.shell,
        };
      });

      // Edges first, points over them.
      for (const [a, b] of GEOMETRY.links) {
        const pa = projected[a];
        const pb = projected[b];
        const depth = (pa.depth + pb.depth) / 2;
        const band = Math.max(pa.band, pb.band);
        const alpha = Math.min(0.3, 0.05 + depth * 0.18 + band * 0.16);
        context.strokeStyle = `rgb(${ink} / ${alpha.toFixed(3)})`;
        context.lineWidth = Math.min(1.1, 0.5 + depth * 0.6) * dpr;
        context.beginPath();
        context.moveTo(pa.sx, pa.sy);
        context.lineTo(pb.sx, pb.sy);
        context.stroke();
      }

      for (const p of projected) {
        const radius = (p.shell === 1 ? 1.1 : 0.8) * (0.8 + p.depth) * dpr;
        const alpha = 0.25 + p.depth * 0.5 + p.band * 0.25;
        // The swept band used to read as WHITE against blue nodes — a hue
        // change. With one ink it is the same ink carried harder, which is
        // the reading the alpha was already half-doing.
        context.fillStyle = `rgb(${ink} / ${Math.min(
          1,
          p.band > 0.55 ? alpha + 0.2 : alpha,
        ).toFixed(3)})`;
        context.beginPath();
        context.arc(p.sx, p.sy, radius, 0, Math.PI * 2);
        context.fill();
      }
    };

    if (reduced) {
      draw(FRAME_MS + 1);
    } else {
      raf = requestAnimationFrame(draw);
    }
    return () => cancelAnimationFrame(raf);
  }, []);

  return <canvas ref={canvasRef} className="crew-core-canvas" aria-hidden="true" />;
}
