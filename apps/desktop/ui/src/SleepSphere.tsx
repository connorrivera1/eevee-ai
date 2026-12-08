import { useEffect, useRef } from "react";
import "./sleepSphere.css";

/**
 * THE SLEEP MARK — the point-sphere Eevee rests as.
 *
 * Owner direction, 2026-08-05, with a new reference frame: the sleep screen is
 * NOT the ring. It is a small blue sphere built out of scattered points, with
 * the wordmark lying across its middle, over a navy ground with the clock and
 * date beneath it. That supersedes the 2026-07-30 decision that put THE ONE
 * EEVEE RING on every surface including sleep — the ring is still the one mark
 * everywhere she is awake; this is what she looks like asleep.
 *
 * ── The correction of 2026-08-05, from the ZOOMED frame ──────────────────
 *
 * He sent the frame again, magnified as far as it would go, and said to make
 * it match with no exceptions. Held next to it, the first build was the wrong
 * KIND of object, and in three specific ways. Every number below is measured
 * off that frame (sphere centred at (528,924), radius 101px in the photo);
 * the ratios, not the raw values, are what this file reproduces.
 *
 *   IT WAS A MARBLE. The body was drawn in CSS at 62–96% of --eve-mid, a
 *   solid saturated blue disc. Sample the frame instead and the sphere's
 *   interior is rgb(28 54 95) against a ground of rgb(32 41 66) — only about
 *   27% brighter than the navy it sits on. It is a TRANSLUCENT MEMBRANE that
 *   the points are visible through, not a painted ball. What made the old one
 *   read as solid was alpha six times too high.
 *
 *   ITS EDGE WAS A PERFECT CIRCLE. The frame's silhouette is visibly lumpy —
 *   a wobbling outline with a brighter blue rim following every bulge, which
 *   is where nearly all of the object's colour lives: rgb(31 77 137) at the
 *   edge against rgb(28 54 95) two thirds of the way in. A CSS radial
 *   gradient cannot bulge, which is why the body moved onto the canvas.
 *
 *   ITS FIELD WAS TOO SPARSE AND TOO EVEN. 120 points on a Fibonacci lattice
 *   is an even dusting. The frame is far denser — 1424 pixels inside the
 *   silhouette read above half-white, ~4.4% coverage — and irregular with it.
 *   See the note on `POINT_COUNT` for the three distributions this went
 *   through before landing on the one the reference actually has.
 *
 * And there is NO HALO. At 1.05 radii the frame is already back to the
 * ground's own navy, so the outer glow this file used to throw is gone.
 *
 * IT TURNS, AND IT TURNS IN 3D. The owner, watching the reference clips:
 * "these orbs in the videos of the screenshots, they move around." A first
 * pass drew the points as static SVG and spun the whole group with a CSS
 * `rotate` — which is a picture of a sphere rotating about the axis pointing
 * at you, i.e. a turning disc. Nothing crosses the silhouette, nothing passes
 * behind, and it reads as a decal being spun. So the points are held as real
 * unit vectors, rotated about a tilted axis every frame, and projected
 * orthographically: points genuinely wrap around the back, dim as they go,
 * and come up the other limb.
 *
 * Canvas rather than SVG, for that reason: this is ~300 marks re-placed every
 * frame, and 300 DOM nodes with per-frame attribute writes is a layout and
 * style-recalc storm on the one screen that runs for eight hours at a time.
 * One canvas is a single composited layer and a few hundred arc fills.
 *
 * Built from a fixed seed, never `Math.random`: this is the resting screen and
 * it must come up identical on every launch.
 */

/**
 * How many points the shell carries — and how they are placed, which took
 * three attempts and is the whole texture of this mark.
 *
 * The frame's field is dense and it is UNEVEN: knots of specks with bare
 * membrane between them, like constellations. Two constructions were tried
 * and both were wrong in opposite directions:
 *
 *   A FIBONACCI LATTICE (the first build, 120 points) is the standard
 *   equal-area construction and therefore the one distribution that CANNOT
 *   clump. It reads as an even dusting, or — at higher counts — as a woven
 *   mesh, because its spiral arms become legible.
 *
 *   EXPLICIT KNOTS — pick 16–34 centres, throw 3–15 points into a small cap
 *   around each — overshot badly. Those are not the reference's gentle
 *   crowding; on screen they are white continents, and no amount of shrinking
 *   the dots or the caps fixed it, because the problem is that real clumping
 *   is not designed, it is what randomness does on its own.
 *
 *   PLAIN UNIFORM DRAWS clump on their own — which sounded right, and
 *   is still wrong. Poisson scatter's clumps are the deep kind: a dozen
 *   points inside one dot's width, with a bare patch beside it. On screen
 *   that is a white smudge on one shoulder of the sphere.
 *
 * What the reference actually has is BLUE NOISE: irregular, no two specks
 * touching, no bald patches either. So the points are drawn at random and
 * then rejected if they land within `MIN_SEPARATION` of one already placed —
 * the same dart-throwing that gives a good dither its texture. It keeps the
 * randomness that the lattice lacked and drops the piling that plain
 * randomness brings.
 */
const POINT_COUNT = 300;

/**
 * How close two specks may sit, in radians on the unit sphere.
 *
 * The mean nearest-neighbour spacing for 300 points is about 2/√300 ≈ 0.115,
 * so 0.075 rejects the piles without being so strict that the sampler
 * exhausts its attempts and returns short of the count.
 */
const MIN_SEPARATION = 0.1;

/** Dart-throwing attempts per accepted point before giving up on it. */
const PLACEMENT_TRIES = 40;

/** Seconds for one full revolution. Slow: this is a resting face. */
const PERIOD_SECONDS = 74;

/**
 * Redraw rate. 30fps, not 60: the motion is a third of a degree per frame at
 * this period, so half the frames buy nothing the eye can resolve and this
 * screen is the one that runs all night on battery.
 */
const FRAME_MS = 1000 / 30;

/** A point on the unit sphere, plus its own size bias. */
interface Vec {
  x: number;
  y: number;
  z: number;
  /** Per-point size multiplier, so the field is not uniform grain. */
  grain: number;
}

/** A speck of the field that has drifted off the body, in unit box coords. */
interface Stray {
  /** −1…1 from the centre, in radii. */
  x: number;
  y: number;
  size: number;
  alpha: number;
}

let seed = 20260805;
const rand = () => {
  seed = (seed * 1103515245 + 12345) & 0x7fffffff;
  return seed / 0x7fffffff;
};

/** A uniformly distributed direction on the unit sphere. */
function direction(z: number, theta: number): Vec {
  const ring = Math.sqrt(Math.max(0, 1 - z * z));
  return {
    x: Math.cos(theta) * ring,
    y: z,
    z: Math.sin(theta) * ring,
    grain: 1,
  };
}

const POINTS: Vec[] = (() => {
  const out: Vec[] = [];
  const floor = Math.cos(MIN_SEPARATION);
  for (let index = 0; index < POINT_COUNT; index += 1) {
    for (let attempt = 0; attempt < PLACEMENT_TRIES; attempt += 1) {
      // z uniform on [−1,1] with the ring radius from sqrt(1−z²) is the
      // standard area-preserving draw: without it the points pile up at the
      // poles and the shell has two bald patches at the equator.
      const point = direction(1 - 2 * rand(), rand() * Math.PI * 2);
      // Dot product against every point already placed — the cosine of the
      // angle between them, so one comparison against cos(separation) is the
      // whole test, with no trigonometry inside the loop.
      let clear = true;
      for (const placed of out) {
        if (point.x * placed.x + point.y * placed.y + point.z * placed.z > floor) {
          clear = false;
          break;
        }
      }
      if (!clear) continue;
      // A narrow size spread. Wide, and the largest specks read as a nearer,
      // separate object drifting over the field.
      point.grain = 0.74 + rand() * 0.46;
      out.push(point);
      break;
    }
  }
  return out;
})();

/**
 * The few specks the frame shows OFF the body, out in the navy. They are
 * plain round dots there — the same field the sphere is made of, thrown
 * clear of it — which is why the sleep face no longer draws the HUD's
 * `×` and tick registration marks around the orb: those are chrome, and
 * this screen has none.
 */
const STRAYS: Stray[] = (() => {
  const out: Stray[] = [];
  for (let index = 0; index < 16; index += 1) {
    // Rejection-free: pick an angle and a radius outside the body.
    const angle = rand() * Math.PI * 2;
    const radius = 1.08 + rand() * 0.5;
    out.push({
      x: Math.cos(angle) * radius,
      y: Math.sin(angle) * radius,
      size: 0.6 + rand() * 0.7,
      alpha: 0.2 + rand() * 0.5,
    });
  }
  return out;
})();

/**
 * THE SILHOUETTE'S WOBBLE — three harmonics, measured by eye off the frame's
 * outline: one slow lobe that makes the ball lopsided, one mid ripple, one
 * fine crimp. Amplitudes are fractions of the radius and deliberately small;
 * past ~8% the object stops reading as a sphere and starts reading as a blob.
 */
const WOBBLE: Array<{ harmonic: number; amplitude: number; phase: number; drift: number }> = [
  { harmonic: 3, amplitude: 0.036, phase: 0.7, drift: 0.6 },
  { harmonic: 7, amplitude: 0.022, phase: 2.1, drift: -0.35 },
  { harmonic: 13, amplitude: 0.011, phase: 4.4, drift: 0.18 },
];

/** Steps around the silhouette. 220 is smooth at any size this mark is drawn. */
const OUTLINE_STEPS = 220;

interface SleepSphereProps {
  /** The wordmark lying across the sphere's middle. */
  label?: string;
}

export default function SleepSphere({ label = "EEVEE" }: SleepSphereProps) {
  const canvas = useRef<HTMLCanvasElement | null>(null);

  useEffect(() => {
    const element = canvas.current;
    if (element === null) return;
    const context = element.getContext("2d");
    if (context === null) return;

    // The pigments come from the palette rather than from hex literals here,
    // so the sphere follows the canvas if the livery ever moves again.
    const styles = getComputedStyle(element);
    const readTriple = (name: string, fallback: string) => {
      const value = styles.getPropertyValue(name).trim();
      return value === "" ? fallback : value.replace(/\s+/g, " ");
    };
    const mid = readTriple("--eve-mid-rgb", "22 78 158");
    const core = readTriple("--eve-core-rgb", "46 155 255");
    const blue = (triple: string, alpha: number) =>
      `rgba(${triple.split(" ").join(", ")}, ${alpha})`;

    const still = window.matchMedia("(prefers-reduced-motion: reduce)").matches;
    let frame = 0;
    let last = 0;
    // Held rather than read from a clock, so a paused-and-resumed face picks
    // up where it stopped instead of jumping to wherever wall time got to.
    let angle = 0;

    // The canvas is laid out in CSS px and drawn in device px; without the
    // ratio the points render as soft blobs on a Retina panel, which is the
    // one thing this mark cannot be — it is entirely made of small hard dots.
    let radius = 0;
    let mid_ = 0;
    const resize = () => {
      const ratio = window.devicePixelRatio || 1;
      const box = element.getBoundingClientRect();
      const side = Math.max(1, Math.min(box.width, box.height));
      element.width = Math.round(side * ratio);
      element.height = Math.round(side * ratio);
      context.setTransform(ratio, 0, 0, ratio, 0, 0);
      mid_ = side / 2;
      // 0.40 of the box. The wobble adds up to ~7% on top of that and the
      // strays reach 1.58 radii, so the box still contains everything.
      radius = side * 0.4;
    };
    resize();

    /** Traces the lumpy silhouette at `scale` radii into the current path. */
    const outline = (scale: number) => {
      context.beginPath();
      for (let step = 0; step <= OUTLINE_STEPS; step += 1) {
        const theta = (step / OUTLINE_STEPS) * Math.PI * 2;
        let r = 1;
        for (const wave of WOBBLE) {
          r += wave.amplitude * Math.sin(wave.harmonic * theta + wave.phase + angle * wave.drift);
        }
        r *= radius * scale;
        const x = mid_ + Math.cos(theta) * r;
        const y = mid_ + Math.sin(theta) * r;
        if (step === 0) context.moveTo(x, y);
        else context.lineTo(x, y);
      }
      context.closePath();
    };

    const draw = () => {
      const side = mid_ * 2;
      context.clearRect(0, 0, side, side);

      // ── THE MEMBRANE ────────────────────────────────────────────────
      // Alphas here look tiny next to every other glow in this app, and
      // that is the measurement: 27% brighter than the ground in the middle,
      // about 75% brighter at the rim. See the header note.
      context.save();
      outline(1);
      context.clip();
      const body = context.createRadialGradient(mid_, mid_, 0, mid_, mid_, radius * 1.08);
      body.addColorStop(0, blue(mid, 0.2));
      body.addColorStop(0.62, blue(mid, 0.22));
      body.addColorStop(0.88, blue(mid, 0.3));
      body.addColorStop(1, blue(mid, 0.4));
      context.fillStyle = body;
      context.fillRect(0, 0, side, side);

      // The interior is not flat on the frame — there are darker swirls
      // through it, which is most of what says "membrane" rather than
      // "disc". Three soft lobes, turning with the body.
      for (let lobe = 0; lobe < 3; lobe += 1) {
        const spin = angle * (0.5 + lobe * 0.2) + lobe * 2.4;
        const cx = mid_ + Math.cos(spin) * radius * 0.34;
        const cy = mid_ + Math.sin(spin * 0.7) * radius * 0.3;
        const swirl = context.createRadialGradient(cx, cy, 0, cx, cy, radius * 0.62);
        swirl.addColorStop(0, blue(mid, 0.11));
        swirl.addColorStop(1, blue(mid, 0));
        context.fillStyle = swirl;
        context.fillRect(0, 0, side, side);
      }
      context.restore();

      // ── THE RIM ─────────────────────────────────────────────────────
      // Stroked along the lumpy outline rather than laid in as another
      // gradient stop: a circular gradient cannot follow a bulge, so the
      // brightest part of the object would have gone missing exactly where
      // the silhouette is most interesting.
      context.save();
      outline(1);
      context.lineWidth = Math.max(1, radius * 0.055);
      context.strokeStyle = blue(mid, 0.45);
      context.stroke();
      context.lineWidth = Math.max(0.6, radius * 0.018);
      context.strokeStyle = blue(core, 0.16);
      context.stroke();
      context.restore();

      // ── THE FIELD ───────────────────────────────────────────────────
      // The axis is tilted off vertical so the poles are visible and the
      // motion reads as a globe turning rather than as a barrel rolling.
      const tilt = 0.38;
      const sinT = Math.sin(tilt);
      const cosT = Math.cos(tilt);
      const sinA = Math.sin(angle);
      const cosA = Math.cos(angle);
      const field = radius * 0.97;

      for (const point of POINTS) {
        // Spin about the sphere's own y axis…
        const sx = point.x * cosA + point.z * sinA;
        const sz = point.z * cosA - point.x * sinA;
        // …then tip that axis toward the viewer.
        const y = point.y * cosT - sz * sinT;
        const depth = point.y * sinT + sz * cosT;

        // depth −1 (far) … 1 (near). Brightness carries nearly all of the
        // depth cue and size carries a little: a wide size spread makes the
        // near face look like a different, larger object drifting over the
        // far one.
        //
        // The near face runs bright — these are white specks seen THROUGH a
        // thin blue membrane in the reference — and the far face runs very
        // low rather than to nothing, so points still read faintly as they
        // pass behind and the object stays a shell.
        const near = (depth + 1) / 2;
        const px = mid_ + sx * field;
        const py = mid_ + y * field;
        const dot = (0.013 + near * 0.009) * radius * point.grain;

        // NO BLOOM. Each speck is one hard dot.
        //
        // A pass here gave every near point a second, wider, faint disc, on
        // the evidence that the frame's specks are haloed. They are — but that
        // halo is the CAMERA's, a phone lens wide open on a bright screen, and
        // reproducing it put a soft patch under every dot. Wherever two points
        // fell close the patches merged, and the sphere grew white continents
        // that are nowhere in the reference. The specks there are small, hard
        // and separate; what makes them read is contrast against the membrane,
        // not glow.
        // Squared, not linear. Orthographic projection crowds a shell's points
        // toward the limb, and at a linear falloff the half-lit mid-depth ones
        // piled into a bright ring around the edge — the reference's limb is
        // blue membrane with a few specks on it, not a white halo. Squaring
        // holds the brightness on the face turned toward you and lets the
        // shoulder go quiet.
        //
        // The grazing term does the rest, and it is a real effect rather than
        // a fudge: a speck out at the limb is being seen through the membrane
        // nearly edge-on, so far more blue sits between it and the eye than
        // for one facing you. Without it the projection's own crowding still
        // draws a bright ridge around the silhouette at any point count.
        const grazing = (sx * sx + y * y) ** 1.5;
        context.globalAlpha = (0.05 + near ** 1.4 * 0.93) * (1 - grazing * 0.45);
        context.beginPath();
        context.arc(px, py, dot, 0, Math.PI * 2);
        context.fill();
      }

      // The handful that have drifted off the body.
      for (const stray of STRAYS) {
        context.globalAlpha = stray.alpha;
        context.beginPath();
        context.arc(
          mid_ + stray.x * radius,
          mid_ + stray.y * radius,
          stray.size * radius * 0.011,
          0,
          Math.PI * 2,
        );
        context.fill();
      }
      context.globalAlpha = 1;
    };

    // White dots; the blue is the membrane they sit in. Set once — a
    // fillStyle write per point is a state change per point.
    context.fillStyle = "#ffffff";
    draw();

    // Re-measure AND repaint. Writing `element.width` resets the canvas, so a
    // resize that only re-measured left the sphere blank until the next
    // animation frame — which is never on a reduced-motion machine, and is
    // also never while the window is in the background, so the one screen
    // that is meant to sit there all night could sit there empty. Declared
    // after `draw` so the callback cannot reach it before it exists.
    const observer = new ResizeObserver(() => {
      resize();
      context.fillStyle = "#ffffff";
      draw();
    });
    observer.observe(element);

    if (still) {
      return () => observer.disconnect();
    }

    const tick = (now: number) => {
      frame = window.requestAnimationFrame(tick);
      if (now - last < FRAME_MS) return;
      // Advance by real elapsed time, not a fixed step, so a dropped frame
      // slows nothing down and the period is honest.
      const elapsed = last === 0 ? FRAME_MS : now - last;
      last = now;
      angle = (angle + (elapsed / 1000 / PERIOD_SECONDS) * Math.PI * 2) % (Math.PI * 2);
      context.fillStyle = "#ffffff";
      draw();
    };
    frame = window.requestAnimationFrame(tick);

    return () => {
      window.cancelAnimationFrame(frame);
      observer.disconnect();
    };
  }, []);

  return (
    <div className="sleep-sphere" aria-hidden="true">
      <canvas className="sleep-sphere-canvas" ref={canvas} />
      {label !== "" && <span className="sleep-sphere-mark">{label}</span>}
    </div>
  );
}
