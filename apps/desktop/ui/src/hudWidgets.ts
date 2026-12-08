// Floating HUD widgets — the wall of panels Eevee can throw up around
// whatever surface is already on screen.
//
// The owner's ask: asking about a topic should be able to pull up *several*
// things at once — more than one clip, more than one article, a map per place
// the story touches — and those panels should be reachable from anywhere in
// the UI rather than living inside one view. So this layer is deliberately
// orthogonal to `ambientView`: the sentinel, the hub, the news HUD, the map
// and the cortex all keep their own composition, and widgets float above all
// of them.
//
// Everything here is pure. Placement is deterministic and slot-based rather
// than free-floating, for two reasons: panels that overlap each other or the
// orb look like a bug rather than a HUD, and a deterministic layout is one
// that can be asserted on without rendering anything.

export type HudWidgetKind = "video" | "map" | "article" | "image" | "note";

/** The point on the globe a panel's story is about. */
export interface WidgetAnchor {
  latitude: number;
  longitude: number;
}

/** Viewport pixels a panel's entrance grows out of. */
export interface WidgetOrigin {
  x: number;
  y: number;
}

interface HudWidgetBase {
  /**
   * Stable identity. Opening the same thing twice replaces rather than
   * duplicates, so a story mentioned in two segments does not stack two
   * identical players on top of each other.
   */
  id: string;
  title: string;
  subtitle?: string;
  /** Where this came from, shown in the panel header. */
  source?: string;
  /**
   * Where the story behind this panel happened, when it named a place that
   * resolved. Carried on the widget rather than looked up when the wall
   * opens, because coverage is warmed whole segments ahead of being shown.
   */
  anchor?: WidgetAnchor;
  /**
   * Screen point the panel appears to emerge from, stamped by `withOrigins`
   * at the moment the wall opens.
   *
   * A pixel and not a coordinate on purpose: the camera is still moving, and
   * an entrance is a single 500ms gesture that should launch from where the
   * place was when it started rather than chase it across the frame.
   */
  origin?: WidgetOrigin;
}

export interface HudVideoWidget extends HudWidgetBase {
  kind: "video";
  /** A directly playable URL; embeds refuse this app's origin. */
  streamUrl: string;
  /** True for a rolling channel rather than a fixed clip. */
  live?: boolean;
}

export interface HudMapWidget extends HudWidgetBase {
  kind: "map";
  latitude: number;
  longitude: number;
  zoom?: number;
}

export interface HudArticleWidget extends HudWidgetBase {
  kind: "article";
  /** Always present and always http(s): the runtime dropped anything else. */
  url: string;
  body: string;
  published_at_unix_ms?: number;
}

/**
 * The newsroom's own picture of the story.
 *
 * Free, in the sense that matters: every RSS feed the provider already reads
 * carries `media:thumbnail` or an enclosure, `parse_rss_items` has always
 * extracted it into `image_url`, and until now the only thing that ever read
 * that field was the news view's own layout. The owner asked for images on
 * the wall and the data was already in the process.
 *
 * A still is also the one panel kind that is honest in a dark room and
 * instant on a slow link — it needs no resolver subprocess, no decode, and no
 * second network round trip beyond the image itself.
 */
export interface HudImageWidget extends HudWidgetBase {
  kind: "image";
  /** Always http(s); the gatherer drops anything else. */
  imageUrl: string;
  /** The article the picture was filed with, when there is one. */
  url?: string;
}

/**
 * A panel that states something rather than showing it — used to say plainly
 * that a lookup found nothing, instead of leaving a gap the owner has to
 * interpret.
 */
export interface HudNoteWidget extends HudWidgetBase {
  kind: "note";
  lines: string[];
}

export type HudWidget =
  | HudVideoWidget
  | HudMapWidget
  | HudArticleWidget
  | HudImageWidget
  | HudNoteWidget;

/**
 * How many panels may be on screen at once.
 *
 * The owner asked for "as many as it needs". This is what it needs before the
 * constraint stops being the idea and starts being the machine: every video
 * widget is a live decode, and every map widget is its own WebGL context, of
 * which a browser grants a small and finite number before it starts silently
 * dropping the oldest — a failure that looks like a rendering bug rather than
 * a limit. Past this, the oldest panel is closed to make room, which is
 * visible and understandable.
 */
export const MAX_WIDGETS = 8;

/** Tighter cap on the WebGL-backed kind specifically. */
export const MAX_MAP_WIDGETS = 3;

export interface WidgetSlot {
  /** Percentages of the viewport, so the layout scales with the window. */
  left: number;
  top: number;
  width: number;
  height: number;
}

/**
 * Where panels go, in preference order.
 *
 * Hand-placed rather than computed so the wall reads as a composition instead
 * of a grid: bigger panels take the upper band where the eye lands first,
 * supporting panels flank them. The regions this deliberately never uses are
 * the bottom-centre (the dock), the bottom-right (the ring), and the
 * bottom-left (the status tags) — every surface puts chrome there, so a panel
 * would collide with it on all of them.
 *
 * The top band starts at 12% rather than hard against the edge for the same
 * reason: the map surface draws its place card in the top-left corner, and a
 * panel starting higher covered it.
 */
const SLOTS: WidgetSlot[] = [
  { left: 3.5, top: 12, width: 30, height: 27 },
  { left: 66.5, top: 12, width: 30, height: 27 },
  { left: 3.5, top: 41, width: 30, height: 27 },
  { left: 66.5, top: 41, width: 30, height: 27 },
  { left: 35.5, top: 12, width: 29, height: 25 },
  { left: 35.5, top: 40, width: 29, height: 25 },
  { left: 3.5, top: 70, width: 24, height: 22 },
  { left: 72.5, top: 70, width: 24, height: 22 },
];

/** The slot a panel occupies, given its position in the open list. */
export function slotFor(index: number): WidgetSlot {
  return SLOTS[index % SLOTS.length];
}

export function slotCount(): number {
  return SLOTS.length;
}

/**
 * Add widgets to the open set.
 *
 * Newest last, deduplicated by id, capped. Returns a new array — callers hold
 * this in React state and must not mutate it.
 */
export function openWidgets(
  open: readonly HudWidget[],
  incoming: readonly HudWidget[],
): HudWidget[] {
  const next = [...open];
  for (const widget of incoming) {
    const existing = next.findIndex((candidate) => candidate.id === widget.id);
    if (existing >= 0) {
      // Replace in place: re-opening the same panel refreshes it without
      // making it jump to a different slot, which would read as a new panel.
      next[existing] = widget;
      continue;
    }
    next.push(widget);
  }

  // Trim the WebGL-backed kind first and independently, so a burst of maps
  // cannot evict every video on screen.
  let maps = next.filter((widget) => widget.kind === "map").length;
  while (maps > MAX_MAP_WIDGETS) {
    const oldest = next.findIndex((widget) => widget.kind === "map");
    next.splice(oldest, 1);
    maps -= 1;
  }
  while (next.length > MAX_WIDGETS) {
    next.shift();
  }
  return next;
}

function clamp(value: number, min: number, max: number): number {
  // NaN carries no direction to point in, and a panel launched from it never
  // animates at all — the middle of the frame is the honest nothing. An
  // infinity does carry a direction, and the clamp below reads it correctly.
  if (Number.isNaN(value)) return (min + max) / 2;
  return Math.min(Math.max(value, min), max);
}

/**
 * Stamp each anchored panel with the screen point it should grow out of.
 *
 * The owner's ask, verbatim: videos should literally pop up from the location
 * Eevee is talking about. A panel that fades into a slot is a panel that
 * could be about anywhere; one that launches from the point on the map ties
 * the footage to the ground it came from without a word being spoken.
 *
 * `project` is the live camera's, so this is called when the wall opens
 * rather than when its contents were gathered. A widget with no anchor, or
 * one whose anchor cannot be projected because no map is mounted, is passed
 * through untouched and keeps the ordinary entrance — fail closed, because a
 * guessed origin is a panel flying out of the wrong country.
 */
export function withOrigins(
  widgets: readonly HudWidget[],
  project: (anchor: WidgetAnchor) => WidgetOrigin | null,
  viewport: { width: number; height: number },
): HudWidget[] {
  return widgets.map((widget) => {
    if (widget.anchor === undefined) return widget;
    const point = project(widget.anchor);
    if (point === null) return widget;
    // Somewhere off the edge of the frame projects to a point that can be
    // tens of thousands of pixels out, which reads as a panel arriving from
    // nowhere at an impossible speed. Clamped to the frame it still carries
    // the direction the place lies in, which is the part that means
    // something.
    return {
      ...widget,
      origin: {
        x: clamp(point.x, 0, viewport.width),
        y: clamp(point.y, 0, viewport.height),
      },
    };
  });
}

/**
 * The wall, minus what a dark room must not be given.
 *
 * Footage is the loud half of a wall: it moves, it lights the room, and it is
 * the one kind that can end up audible. Everything silent — the map, the
 * articles, the notes — still opens, on exactly the reasoning the breaking
 * news path already uses: the banner stays because it is silent, and the
 * speech waits because it is not.
 *
 * The gate's own answer is passed in rather than read here so this stays
 * pure, and so the caller decides which clock the decision is made against.
 */
export function quietSafeWidgets(
  widgets: readonly HudWidget[],
  mayInterrupt: boolean,
): HudWidget[] {
  if (mayInterrupt) return [...widgets];
  return widgets.filter((widget) => widget.kind !== "video");
}

/**
 * Reorder so the wall reads as a mix rather than a block of one kind.
 *
 * Slots are assigned in list order, so without this every clip lands in the
 * first slots and every article in the last — the owner asked for the panels
 * to be mixed, and a wall segregated by type reads as two walls. Round-robins
 * across kinds while preserving each kind's own ranking, so the best clip and
 * the best article are both in the first row.
 */
export function interleaveByKind(open: readonly HudWidget[]): HudWidget[] {
  const byKind = new Map<HudWidgetKind, HudWidget[]>();
  for (const widget of open) {
    const bucket = byKind.get(widget.kind) ?? [];
    bucket.push(widget);
    byKind.set(widget.kind, bucket);
  }
  // Maps first: the place anchors the story the other panels are about.
  // Images sit between the moving and the reading kinds — they carry the
  // story faster than an article and cost nothing a clip costs.
  const order: HudWidgetKind[] = ["map", "video", "image", "article", "note"];
  const out: HudWidget[] = [];
  let drained = false;
  while (!drained) {
    drained = true;
    for (const kind of order) {
      const bucket = byKind.get(kind);
      const next = bucket?.shift();
      if (next !== undefined) {
        out.push(next);
        drained = false;
      }
    }
  }
  return out;
}

export function closeWidget(
  open: readonly HudWidget[],
  id: string,
): HudWidget[] {
  return open.filter((widget) => widget.id !== id);
}

export function closeWidgetsOfKind(
  open: readonly HudWidget[],
  kind: HudWidgetKind,
): HudWidget[] {
  return open.filter((widget) => widget.kind !== kind);
}

/**
 * One line describing what is on screen, for Eevee to speak or the HUD to
 * print. Honest about counts rather than rounding to "some".
 */
export function describeWidgets(open: readonly HudWidget[]): string {
  if (open.length === 0) return "No panels open.";
  const counts = new Map<HudWidgetKind, number>();
  for (const widget of open) {
    counts.set(widget.kind, (counts.get(widget.kind) ?? 0) + 1);
  }
  const label: Record<HudWidgetKind, [string, string]> = {
    video: ["clip", "clips"],
    map: ["map", "maps"],
    article: ["article", "articles"],
    image: ["picture", "pictures"],
    note: ["note", "notes"],
  };
  const parts = (["video", "map", "image", "article", "note"] as HudWidgetKind[])
    .filter((kind) => (counts.get(kind) ?? 0) > 0)
    .map((kind) => {
      const count = counts.get(kind) ?? 0;
      return `${count} ${label[kind][count === 1 ? 0 : 1]}`;
    });
  if (parts.length === 1) return `${parts[0]} on screen.`;
  const last = parts.pop();
  return `${parts.join(", ")} and ${last} on screen.`;
}
