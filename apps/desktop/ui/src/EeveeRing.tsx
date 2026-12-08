import type { CSSProperties } from "react";
import "./eeveeRing.css";

/**
 * The debris, computed once at module load.
 *
 * Deterministic — a fixed-seed LCG, not `Math.random` — because these are
 * decoration, and decoration that re-scatters on every render is a flicker
 * rather than a sparkle. Scattered in an annulus outside the crescents so
 * nothing lands on the ring or the wordmark.
 */
const SPECKS = (() => {
  let state = 20260804;
  const rand = () => {
    state = (state * 1103515245 + 12345) & 0x7fffffff;
    return state / 0x7fffffff;
  };
  return Array.from({ length: 26 }, (_, index) => {
    const angle = rand() * Math.PI * 2;
    const radius = 0.34 + rand() * 0.15;
    const duration = 5.6 + rand() * 4.8;
    return {
      x: Math.round((50 + Math.cos(angle) * radius * 100) * 100) / 100,
      y: Math.round((50 + Math.sin(angle) * radius * 100) * 100) / 100,
      turn: Math.round((angle * 180) / Math.PI),
      streak: index % 5 === 0,
      // Negative delays populate the field immediately instead of making a
      // newly mounted orb wait several seconds before its first mote appears.
      delay: Math.round(-rand() * duration * 100) / 100,
      duration: Math.round(duration * 100) / 100,
      drift: Math.round((0.9 + rand() * 1.8) * 100) / 100,
      scale: Math.round((0.68 + rand() * 0.62) * 100) / 100,
      alpha: Math.round((0.56 + rand() * 0.34) * 100) / 100,
    };
  });
})();

/**
 * Sparse fixed reticle measured from IMG_2040/2041: one cardinal hairline and
 * one paired diagonal mark in each quadrant. The rotating sweep arcs supply
 * the motion; repeating barcode clusters made the idle face visibly busier
 * than the supplied screen.
 */
const TICK_RADIUS = 55;
const TICKS = [
  { off: 0, len: 3.2, thick: 0.62, ink: 0.58 },
];
const DIAGONAL_TICKS = [
  { off: -1.25, len: 3.4, thick: 0.72, ink: 0.68 },
  { off: 1.25, len: 3.4, thick: 0.72, ink: 0.68 },
];

/*
 * The cardinal barcode clusters from `orb_ring.jpg` were tried here on
 * 2026-08-06 (active-states only) and the owner rejected them the same day,
 * pointing at the idle frames: "I don't like all this extra stuff around
 * the orb." The reticle below and the motes are the ONLY furniture the orb
 * carries now. Do not reintroduce the clusters.
 */

interface EeveeRingProps {
  /**
   * Outer diameter in px. Omit to fill the container — which is what the
   * sentinel, news and map surfaces do, so each keeps the exact (often
   * responsive) size it already had.
   */
  size?: number;
  /** The wordmark inside the ring. */
  label?: string;
  /**
   * Extra classes for surface-specific placement/state hooks. The ring's own
   * appearance never varies by surface.
   */
  className?: string;
  /**
   * Make the ring the microphone switch.
   *
   * Omitted on the surfaces where the ring is chrome rather than presence — the
   * radial menu's centre, for one — so those keep behaving as decoration. Where
   * it IS supplied, the ring becomes a real button: focusable, keyboard
   * operable, and named for a screen reader.
   */
  onToggleMute?: () => void;
  /** Whether the microphone is currently off. Drives `is-muted`. */
  muted?: boolean;
}

/**
 * THE ONE EEVEE RING — every Eevee orb on every surface.
 *
 * Rebuilt 2026-08-04 to the owner's own reference photograph — the JARVIS orb
 * — chosen from a sheet of six as "Faithful", then extended on his direction:
 * "you see how in the reference image there was a glow in the background as
 * well? I want that too. And I want those lines to swirl around the main orb."
 *
 * Re-measured 2026-08-06 against `docs/reel-reference/frames/orb_ring.jpg`,
 * the 4× upscale of his reel, on the standing instruction that the UI is to be
 * a 1:1 replica. The bloom was already right — `--eve-core-rgb` IS the
 * reference azure — so nothing here touches it. What was missing was every
 * HARD thing sitting on top of the soft light, and that is what this pass
 * added: the crisp near-white ring stroke, the three sweep arcs at their
 * measured radii and lengths, and the cardinal tick clusters.
 *
 * So the object is five things, outside → in, which is also paint order:
 *
 *   1. THE TICKS. Sparse cardinal and diagonal marks outside the bloom. They
 *      never move — they are the fixed frame the sweeps turn against.
 *   2. THE ROOM. A wide, soft bloom thrown well outside the orb — the light
 *      it casts on the surface behind it. Most of what the reference is.
 *   3. THE SWEEPS. Three separate arcs at three radii and three lengths: a
 *      thick white one hugging the ring, a thin azure thread further out, and
 *      a second thick white one further out still. Each SWIRLS on its own
 *      clock and its own direction, which is what makes the orb read as an
 *      instrument rather than as a loading spinner.
 *   4. THE RING. One crisp near-white circle at r=30 with a faint cyan-green
 *      cast — the hard edge inside the soft light.
 *   5. THE MARK. EEVEE enclosed by the ring, thin and wide-tracked exactly as
 *      the reference sets it.
 *
 * Line weight: hairlines are `vector-effect: non-scaling-stroke`, so a 152px
 * docked ring and a 330px hub ring carry the *same* hairline weight and read
 * identically. Masses — the glow bodies and the two thick sweeps — scale with
 * the box instead, because their widths were measured as a FRACTION of the
 * ring's diameter and a fixed px cannot hold a fraction at two sizes. That is
 * the same split `.eevee-arc-glow` has always made, applied to the sweeps.
 *
 * Do not fork this for a surface. If a surface needs different state
 * colouring, drive it with a class on an ancestor.
 */
export default function EeveeRing({
  size,
  label = "EEVEE",
  className,
  onToggleMute,
  muted = false,
}: EeveeRingProps) {
  // A real `<button>` when it does something, a decorative `<span>` when it
  // does not. Not a `<span onClick>` in both cases: the ring is the only mic
  // control on most of these surfaces, and one that cannot be reached by
  // keyboard is a control the owner does not have when his hands are elsewhere.
  const Tag = onToggleMute ? "button" : "span";
  return (
    <Tag
      type={onToggleMute ? "button" : undefined}
      className={`eevee-ring${className === undefined ? "" : ` ${className}`}${
        onToggleMute ? " is-switch" : ""
      }${muted ? " is-muted" : ""}`}
      style={
        size === undefined
          ? undefined
          : { width: `${size}px`, height: `${size}px` }
      }
      onClick={onToggleMute}
      // Hidden from assistive tech only while it is decoration. A button that
      // announces nothing is worse than no button.
      aria-hidden={onToggleMute ? undefined : true}
      aria-pressed={onToggleMute ? muted : undefined}
      aria-label={
        onToggleMute
          ? muted
            ? "Eevee's microphone is off. Turn it back on."
            : "Eevee is listening. Mute her microphone."
          : undefined
      }
    >
      {/*
        The reticle. One cardinal hairline and one diagonal pair in each
        quadrant, drawn first so every lit thing paints over them.
        `overflow: visible` is load-bearing: the marks sit just beyond the
        ring's sweep field rather than being clipped to the SVG box.

        Not rotated, not animated. See the note on TICKS.
      */}
      <svg className="eevee-ring-ticks" viewBox="0 0 100 100" aria-hidden="true">
        {[0, 90, 180, 270].map((turn) => (
          <g key={turn} transform={`rotate(${turn} 50 50)`}>
            {TICKS.map((bar, index) => (
              <rect
                key={index}
                className="eevee-tick"
                x={50 + bar.off - bar.thick / 2}
                y={50 - TICK_RADIUS - bar.len / 2}
                width={bar.thick}
                height={bar.len}
                opacity={bar.ink}
              />
            ))}
          </g>
        ))}
        {[45, 135, 225, 315].map((turn) => (
          <g key={`diagonal-${turn}`} transform={`rotate(${turn} 50 50)`}>
            {DIAGONAL_TICKS.map((bar, index) => (
              <rect
                key={index}
                className="eevee-tick eevee-tick-diagonal"
                x={50 + bar.off - bar.thick / 2}
                y={50 - TICK_RADIUS - bar.len / 2}
                width={bar.thick}
                height={bar.len}
                opacity={bar.ink}
              />
            ))}
          </g>
        ))}
      </svg>

      {/*
        The sweeps. Each one is a PAIR — a soft azure body and a hard bright
        stroke on the same path — because that pair is what the reference
        shows: light with a lit filament running through it, not a coloured
        line and not a white line.

        Each sits in its own group turning at its own rate and direction, so
        they drift past one another. One group spinning all three would read
        as a wheel; three read as weather, and the reel is unambiguous that
        the rates differ.

        Geometry measured off `orb_ring.jpg` against the fitted ring circle
        (centre 696.5/754.3, R = 269.24px), expressed here in ring-radii and
        then in viewBox units (1 R = 30 units). Angles are the reference's own
        angles at that instant — the arcs turn, so the absolute positions are
        a starting phase, but the RADII and LENGTHS are the identity of each
        arc and those are exact:

          lead    r 1.033 R → 31.0    span 54.5°  stroke 0.053 R → 1.60
          thread  r 1.365 R → 41.0    span 88.5°  stroke 0.027 R → 0.80
          far     r 1.536 R → 46.1    span 29.5°  stroke 0.069 R → 2.05

        `lead` and `far` are the reference's two THICK bright-white arcs with
        rounded caps — its brightest objects, and previously the biggest thing
        missing from ours. `thread` is the thin azure one that runs from about
        9 o'clock round to 6.

        The paths are explicit arc geometry rather than dashed circles. A
        dashed `<circle>` with `pathLength` is how the previous orb broke:
        WebKit ignores `pathLength` on a circle, the dash measured against the
        real circumference instead, and one intended crescent rendered as
        three scattered fragments — on the app's own engine, so that was the
        shipping look.
      */}
      <svg className="eevee-ring-orbit" viewBox="0 0 100 100" aria-hidden="true">
        <g className="eevee-swirl eevee-swirl-lead">
          <path
            className="eevee-arc eevee-arc-glow"
            d="M 38.39 78.74 A 31 31 0 0 0 66.66 76.15"
            strokeWidth="4.6"
          />
          <path
            className="eevee-arc eevee-arc-sweep"
            d="M 38.39 78.74 A 31 31 0 0 0 66.66 76.15"
            strokeWidth="1.6"
          />
        </g>
        <g className="eevee-swirl eevee-swirl-thread">
          <path
            className="eevee-arc eevee-arc-glow"
            d="M 9.04 51.79 A 41 41 0 0 0 50.72 90.99"
            strokeWidth="2.4"
          />
          <path
            className="eevee-arc eevee-arc-thread"
            d="M 9.04 51.79 A 41 41 0 0 0 50.72 90.99"
            strokeWidth="0.8"
          />
        </g>
        <g className="eevee-swirl eevee-swirl-far">
          <path
            className="eevee-arc eevee-arc-glow"
            d="M 17.69 82.88 A 46.1 46.1 0 0 0 38.07 94.53"
            strokeWidth="5.2"
          />
          <path
            className="eevee-arc eevee-arc-sweep"
            d="M 17.69 82.88 A 46.1 46.1 0 0 0 38.07 94.53"
            strokeWidth="2.05"
          />
        </g>
      </svg>

      <svg className="eevee-ring-svg" viewBox="0 0 100 100">
        {/* The well. In the reference the disc the ring encloses is not just
            unlit — it is DARKER than the field around it, and the background
            grid does not run through it. That only happens if something is
            actually filling the circle, so something does. Drawn first, so
            the halo and the ring both sit on top of it. */}
        <circle className="eevee-ring-well" cx="50" cy="50" r="30" />
        {/* The light sitting directly behind the ring, so the circle reads
            as a lit filament rather than as a drawn line. */}
        <circle className="eevee-ring-halo" cx="50" cy="50" r="30" />
        {/* The mark itself: one crisp white circle enclosing the wordmark. */}
        <circle className="eevee-ring-circle" cx="50" cy="50" r="30" />
      </svg>

      {/* The debris. Positioned in the ring's own percentage space so it
          scales with every size the mark is used at, and seeded from a
          constant so it never re-scatters on a re-render. */}
      <span className="eevee-ring-motes" aria-hidden="true">
        {SPECKS.map((speck, index) => (
          <span
            key={index}
            className={`eevee-mote${speck.streak ? " is-streak" : ""}`}
            style={{
              left: `${speck.x}%`,
              top: `${speck.y}%`,
              "--mote-turn": `${speck.turn}deg`,
              "--mote-delay": `${speck.delay}s`,
              "--mote-duration": `${speck.duration}s`,
              "--mote-drift": `${speck.drift}cqw`,
              "--mote-drift-far": `${Math.round(speck.drift * 1.22 * 100) / 100}cqw`,
              "--mote-scale": speck.scale,
              "--mote-alpha": speck.alpha,
              "--mote-alpha-mid": Math.round(speck.alpha * 0.62 * 100) / 100,
            } as CSSProperties}
          />
        ))}
      </span>

      {label !== "" && <span className="eevee-ring-mark">{label}</span>}
      {/* The slash. Drawn only when muted, in the ring's own geometry so it
          scales with every size the mark is used at. */}
      {muted && (
        <svg className="eevee-ring-slash" viewBox="0 0 100 100" aria-hidden="true">
          <path d="M 28.8 28.8 L 71.2 71.2" />
        </svg>
      )}
    </Tag>
  );
}
