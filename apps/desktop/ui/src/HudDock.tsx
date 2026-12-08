import type { DockItem, DockItemId } from "./hudDockModel";

/**
 * The launchers carried by the two reference dock variants.
 *
 * Measured off `docs/reel-reference/frames/orb_dock.jpg` (the 4× upscaled crop
 * of the strip) and confirmed in `map_A.jpg` and `cam_A.jpg`: the reel's dock
 * is a circle-with-a-diagonal (core), a speech bubble, a video camera, a
 * folded map, and a music note — in that order, hairline-divided. The later
 * widget/desk-camera Reel omits only the map slot and keeps the other four in
 * the same order. Those compact variants remain available for exact scene
 * fixtures; the running product uses the paginatable full feature list below.
 *
 * Pointer, keyboard, and rendered order share the same model in either mode.
 */
type ReelGlyph =
  | "core"
  | "today"
  | "calendar"
  | "chat"
  | "camera"
  | "map"
  | "music"
  | "media"
  | "cortex"
  | "crew"
  | "ops"
  | "memory"
  | "architecture"
  | "workspaces"
  | "settings"
  | "brief"
  | "tools";

/**
 * Reference slot → our destination. Read left to right off `orb_dock.jpg`.
 *
 * - `core`  → `clock`, which crossfades to the hub: the resting surface, the
 *   one the model guarantees is always reachable. The reel's first glyph is
 *   its home/core in exactly the same sense.
 * - `chat`  → chat (the compact fixture may show its miniature; the product
 *   tab owns the full conversation surface).
 * - `camera`→ the full-bleed desk camera; gesture mode remains available by
 *   its explicit gesture command.
 * - `map`   → `map`.
 * - `music` → `audio`.
 *
 * The Reel has no glyph for the remaining product destinations, so this
 * compact visual variant stops here. `FEATURE_TABS` restores those routes.
 */
const REEL_DOCK: ReadonlyArray<{ id: DockItemId; glyph: ReelGlyph }> = [
  { id: "clock", glyph: "core" },
  { id: "chat", glyph: "chat" },
  { id: "camera", glyph: "camera" },
  { id: "map", glyph: "map" },
  { id: "audio", glyph: "music" },
];

/**
 * Product tabs remain explicit for every persistent full-screen feature —
 * the OWNER's own strip (2026-08-06, in his words: "Yes, I added new tabs").
 * This supersedes the same-day six-glyph reel cap: the visual language
 * stays 1:1, the destinations are his. Camera is deliberately absent: it
 * is a voice-raised transient surface ("Hey Eevee, open the camera"), not
 * a destination in the tab strip.
 */
const FEATURE_TABS: ReadonlyArray<{ id: DockItemId; glyph: ReelGlyph }> = [
  { id: "clock", glyph: "core" },
  { id: "today", glyph: "today" },
  { id: "calendar", glyph: "calendar" },
  { id: "chat", glyph: "chat" },
  { id: "map", glyph: "map" },
  { id: "audio", glyph: "music" },
  { id: "broadcast", glyph: "media" },
  { id: "cortex", glyph: "cortex" },
  { id: "crew", glyph: "crew" },
  { id: "ops", glyph: "ops" },
  { id: "memory", glyph: "memory" },
  { id: "architecture", glyph: "architecture" },
  { id: "workspaces", glyph: "workspaces" },
  { id: "settings", glyph: "settings" },
];

/**
 * 20px line icons on a 24-unit grid at Lucide's own stroke weight (2), which
 * is what the reference draws — REEL-SPEC §6, "Lucide/Feather weight, white,
 * ~20px". They were 16px at stroke 1.6, which read as a finer, smaller family
 * than the reel's.
 *
 * Geometry for `chat`, `camera`, `map` and `music` is Lucide's, unmodified:
 * each was checked against a thresholded pixel map of `orb_dock.jpg` and the
 * vertex positions land within a pixel or two of the frame once the camera's
 * bloom is allowed for. Deliberately monochrome and stroked so the dock reads
 * as HUD chrome rather than as application iconography — unchanged intent.
 */
function Glyph({ name }: { name: ReelGlyph }) {
  const common = {
    width: 20,
    height: 20,
    viewBox: "0 0 24 24",
    fill: "none",
    stroke: "currentColor",
    strokeWidth: 2,
    strokeLinecap: "round" as const,
    strokeLinejoin: "round" as const,
    "aria-hidden": true,
  };
  switch (name) {
    case "core":
      /*
       * The core mark. The spec calls it "a circle with a diagonal slash",
       * which is what it reads as at 20px, but the pixel map of the upscaled
       * crop shows more than a line: an outer ring, a second broken ring at
       * roughly half the radius, and a bright centre. The slash impression
       * comes from where the inner ring is *open* — the two gaps line up on
       * the upper-right/lower-left diagonal, so the two rings merge along
       * that axis and are separated along the other.
       *
       * Radii are read straight off the frame: with the glyph box measured at
       * ~52px for 24 units, the outer stroke centres at 9.5u and the inner at
       * 5.0u. It is, in effect, a miniature of her own orb, which is the
       * right thing for the glyph that goes home.
       */
      return (
        <svg {...common}>
          <circle cx="12" cy="12" r="9.5" />
          <path d="M16.7 10.29A5 5 0 0 1 10.29 16.7" />
          <path d="M7.3 13.71A5 5 0 0 1 13.71 7.3" />
          <circle cx="12" cy="12" r="1.3" />
        </svg>
      );
    case "chat":
      // Lucide `message-square`. The frame's bubble interior is completely
      // empty — no text rules inside it — so this is the plain bubble, tail
      // at the bottom-left, not `message-square-text`.
      return (
        <svg {...common}>
          <path d="M21 15a2 2 0 0 1-2 2H7l-4 4V5a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2z" />
        </svg>
      );
    case "camera":
      // Lucide `video` — body rectangle plus the lens triangle. The triangle
      // points LEFT (apex inboard, base on the outer edge): in the frame the
      // right-hand shape is bright only near its outer edge at the top and
      // spans the full width at mid-height, which is the signature of an
      // apex-left triangle and rules out the mirrored reading.
      return (
        <svg {...common}>
          <path d="m22 8-6 4 6 4V8Z" />
          <rect x="2" y="6" width="14" height="12" rx="2" />
        </svg>
      );
    case "map":
      // Lucide `map` (the folded-sheet one, not a globe). Predicted fold and
      // corner positions from this path land within ~1px of the frame at
      // every one of the six measurable points, which is what identified it.
      return (
        <svg {...common}>
          <path d="M14.106 5.553a2 2 0 0 0 1.788 0l3.659-1.83A1 1 0 0 1 21 4.619v12.764a1 1 0 0 1-.553.894l-4.553 2.277a2 2 0 0 1-1.788 0l-4.212-2.106a2 2 0 0 0-1.788 0l-3.659 1.83A1 1 0 0 1 3 19.381V6.618a1 1 0 0 1 .553-.894l4.553-2.277a2 2 0 0 1 1.788 0z" />
          <path d="M15 5.764v15" />
          <path d="M9 3.236v15" />
        </svg>
      );
    case "music":
      // Lucide `music`. Ours was already this shape but re-drawn at its own
      // coordinates; restored to Lucide's exact geometry, which matches the
      // frame's head centres and beam slope.
      return (
        <svg {...common}>
          <path d="M9 18V5l12-2v13" />
          <circle cx="6" cy="18" r="3" />
          <circle cx="18" cy="16" r="3" />
        </svg>
      );
    case "media":
      return (
        <svg {...common}>
          <rect x="3" y="4" width="18" height="16" rx="2" />
          <path d="M7 8h5M7 12h10M7 16h7" />
          <path d="m16 7 3 2-3 2z" />
        </svg>
      );
    case "cortex":
      return (
        <svg {...common}>
          <circle cx="12" cy="12" r="2.2" />
          <circle cx="5" cy="7" r="1.6" />
          <circle cx="19" cy="7" r="1.6" />
          <circle cx="5" cy="17" r="1.6" />
          <circle cx="19" cy="17" r="1.6" />
          <path d="m6.4 7.8 3.7 2.8m3.8 0 3.7-2.8m-11.2 8.4 3.7-2.8m3.8 0 3.7 2.8" />
        </svg>
      );
    case "crew":
      return (
        <svg {...common}>
          <circle cx="9" cy="8" r="3" />
          <circle cx="17" cy="9" r="2.2" />
          <path d="M3.5 20a5.5 5.5 0 0 1 11 0M14 15.5a4.5 4.5 0 0 1 6.5 4" />
        </svg>
      );
    case "today":
      // Lucide `list-todo` — the day's plan: one checked box, the work lines
      // beside it. The glyph for "what we are doing today".
      return (
        <svg {...common}>
          <rect x="3" y="5" width="6" height="6" rx="1" />
          <path d="m3 17 2 2 4-4" />
          <path d="M13 6h8" />
          <path d="M13 12h8" />
          <path d="M13 18h8" />
        </svg>
      );
    case "calendar":
      // Lucide `calendar` — the two binding rings and the month rule.
      return (
        <svg {...common}>
          <path d="M8 2v4" />
          <path d="M16 2v4" />
          <rect x="3" y="4" width="18" height="18" rx="2" />
          <path d="M3 10h18" />
        </svg>
      );
    case "ops":
      // Lucide `workflow` — two stages joined by a pipe: dispatched work
      // moving through the crew, which is what the ops board shows.
      return (
        <svg {...common}>
          <rect x="3" y="3" width="8" height="8" rx="2" />
          <path d="M7 11v4a2 2 0 0 0 2 2h4" />
          <rect x="13" y="13" width="8" height="8" rx="2" />
        </svg>
      );
    case "memory":
      // Lucide `book-open` — her journal and vault, readable.
      return (
        <svg {...common}>
          <path d="M12 7v14" />
          <path d="M3 18a1 1 0 0 1-1-1V4a1 1 0 0 1 1-1h5a4 4 0 0 1 4 4 4 4 0 0 1 4-4h5a1 1 0 0 1 1 1v13a1 1 0 0 1-1 1h-6a3 3 0 0 0-3 3 3 3 0 0 0-3-3z" />
        </svg>
      );
    case "architecture":
      return (
        <svg {...common}>
          <rect x="3" y="3" width="6" height="6" rx="1" />
          <rect x="15" y="3" width="6" height="6" rx="1" />
          <rect x="9" y="15" width="6" height="6" rx="1" />
          <path d="M6 9v3h12V9M12 12v3" />
        </svg>
      );
    case "workspaces":
      return (
        <svg {...common}>
          <rect x="3" y="3" width="7" height="7" rx="1" />
          <rect x="14" y="3" width="7" height="7" rx="1" />
          <rect x="3" y="14" width="7" height="7" rx="1" />
          <rect x="14" y="14" width="7" height="7" rx="1" />
        </svg>
      );
    case "settings":
      // Lucide `sliders-horizontal` — the control room: quiet hours, autonomy,
      // limits. Sliders, not a gear: these are dials he sets, not machinery.
      return (
        <svg {...common}>
          <path d="M21 5h-7" />
          <path d="M10 5H3" />
          <path d="M21 12h-9" />
          <path d="M8 12H3" />
          <path d="M21 19h-5" />
          <path d="M12 19H3" />
          <path d="M14 3v4" />
          <path d="M8 10v4" />
          <path d="M16 17v4" />
        </svg>
      );
    case "brief":
      return (
        <svg {...common}>
          <path d="M4 5h16v14H4zM4 8l8 6 8-6" />
          <circle cx="18.5" cy="5.5" r="2.5" fill="currentColor" stroke="none" />
        </svg>
      );
    case "tools":
      return (
        <svg {...common}>
          <circle cx="6" cy="6" r="1.5" />
          <circle cx="12" cy="6" r="1.5" />
          <circle cx="18" cy="6" r="1.5" />
          <circle cx="6" cy="12" r="1.5" />
          <circle cx="12" cy="12" r="1.5" />
          <circle cx="18" cy="12" r="1.5" />
          <circle cx="6" cy="18" r="1.5" />
          <circle cx="12" cy="18" r="1.5" />
          <circle cx="18" cy="18" r="1.5" />
        </svg>
      );
  }
}

interface HudDockProps {
  items: DockItem[];
  onSelect?: (id: DockItemId) => void;
  /** Later widget Reel = four glyphs; map/gesture scenes = five. */
  variant?: "widget" | "map" | "tabs";
}

/**
 * The widget dock. Disabled widgets stay visible and carry their reason as a
 * title, so the owner can see the capability exists and why it is out of
 * reach — the same rule the radial dial follows.
 *
 * Compact variants render `REEL_DOCK`; product tabs render `FEATURE_TABS`.
 * A contextual utility the caller did not supply is skipped rather than
 * painted as a dead control.
 */
export default function HudDock({ items, onSelect, variant = "map" }: HudDockProps) {
  const byId = new Map(items.map((item) => [item.id, item]));
  const slots = variant === "tabs"
    ? FEATURE_TABS
    : variant === "widget"
      ? REEL_DOCK.filter((slot) => slot.id !== "map")
      : REEL_DOCK;
  const shown = slots.flatMap((slot) => {
    const item = byId.get(slot.id);
    return item === undefined ? [] : [{ item, glyph: slot.glyph }];
  });
  if (shown.length === 0) {
    return null;
  }
  return (
    <nav
      className="hud-dock"
      aria-label={variant === "tabs" ? "Eevee feature tabs" : "Eevee widgets"}
      data-dock-variant={variant}
    >
      <div className="hud-dock-shell" role={variant === "tabs" ? "tablist" : undefined}>
        {shown.map(({ item, glyph }) => (
          <button
            key={item.id}
            type="button"
            className={[
              "hud-dock-item",
              item.active ? "is-active" : "",
              item.enabled ? "" : "is-disabled",
              item.badge > 0 ? "has-badge" : "",
            ]
              .filter(Boolean)
              .join(" ")}
            disabled={!item.enabled}
            role={variant === "tabs" ? "tab" : undefined}
            aria-selected={variant === "tabs" ? item.active : undefined}
            aria-current={item.active ? "true" : undefined}
            aria-label={
              item.enabled
                ? item.badge > 0
                  ? `${item.label} — ${item.badge} waiting on you`
                  : item.label
                : `${item.label} — unavailable: ${item.disabled_reason ?? "no reason reported"}`
            }
            title={item.enabled ? item.label : (item.disabled_reason ?? item.label)}
            onClick={
              onSelect === undefined || !item.enabled
                ? undefined
                : () => onSelect(item.id)
            }
          >
            <Glyph name={glyph} />
            {item.badge > 0 && (
              <span className="hud-dock-badge" aria-hidden="true">
                {item.badge > 9 ? "9+" : item.badge}
              </span>
            )}
            <span className="hud-dock-underline" aria-hidden="true" />
          </button>
        ))}
      </div>
    </nav>
  );
}
