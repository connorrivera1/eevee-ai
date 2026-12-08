// HUD feature dock — the icon row centred along the bottom edge of the HUD.
//
// The references contain compact launcher rows, but the product contract is a
// persistent twelve-tab bar: home, today, calendar, chat, map, music,
// news/media, cortex, crew, ops, memory and controls (owner direction,
// 2026-08-08: the day surfaces and the three control rooms are destinations,
// not drawers). Camera is voice-raised and therefore intentionally absent from
// the visible tab bar. Compact widgets are a separate, on-demand presentation
// layer and never change this list or its active tab.

export type DockItemId =
  | "clock"
  | "today"
  | "calendar"
  | "chat"
  | "camera"
  | "cortex"
  | "broadcast"
  | "map"
  | "away_brief"
  | "crew"
  | "ops"
  | "memory"
  | "architecture"
  | "workspaces"
  | "settings"
  | "dial"
  | "audio";

export type DockIcon =
  | "clock"
  | "today"
  | "calendar"
  | "chat"
  | "camera"
  | "cortex"
  | "broadcast"
  | "map"
  | "inbox"
  | "crew"
  | "ops"
  | "memory"
  | "architecture"
  | "workspaces"
  | "settings"
  | "grid"
  | "audio";

export interface DockItem {
  id: DockItemId;
  label: string;
  icon: DockIcon;
  /** The full-screen tab currently in view (utilities are never active). */
  active: boolean;
  enabled: boolean;
  /** Present only when disabled; quoted from the caller. */
  disabled_reason: string | null;
  /** Count needing the owner, rendered as a badge. Zero renders nothing. */
  badge: number;
}

export interface DockAvailability {
  today: boolean;
  calendar: boolean;
  chat: boolean;
  camera: boolean;
  broadcast: boolean;
  map: boolean;
  away_brief: boolean;
  crew: boolean;
  ops: boolean;
  memory: boolean;
  architecture?: boolean;
  workspaces?: boolean;
  settings: boolean;
  dial: boolean;
  audio: boolean;
}

export interface DockInput {
  availability: DockAvailability;
  active: DockItemId;
  variant?: DockVariant;
  /** Items needing the owner, keyed by dock id. */
  attention?: Partial<Record<DockItemId, number>>;
  /** Reasons for unavailable destinations, keyed by dock id. */
  reasons?: Partial<Record<DockItemId, string>>;
}

export type DockVariant = "navigation" | "widget" | "tabs";

export type FullScreenDockSurface =
  | "hub"
  | "today"
  | "calendar"
  | "chat"
  | "camera"
  | "map"
  | "audio"
  | "news"
  | "cortex"
  | "crew"
  | "ops"
  | "memory"
  | "architecture"
  | "workspaces"
  | "settings";

/** The full-screen destination owned by a feature tab; utilities return null. */
export function dockSurfaceFor(
  id: DockItemId,
): FullScreenDockSurface | null {
  switch (id) {
    case "clock":
      return "hub";
    case "today":
      return "today";
    case "calendar":
      return "calendar";
    case "chat":
      return "chat";
    case "camera":
      return "camera";
    case "map":
      return "map";
    case "audio":
      return "audio";
    case "broadcast":
      return "news";
    case "cortex":
      return "cortex";
    case "crew":
      return "crew";
    case "ops":
      return "ops";
    case "memory":
      return "memory";
    case "architecture":
      return "architecture";
    case "workspaces":
      return "workspaces";
    case "settings":
      return "settings";
    case "away_brief":
    case "dial":
      return null;
  }
}

/**
 * One-shot proof that a compact widget request belongs to a fresh owner turn.
 * Runtime presentation requests can be replayed on reconnect, so opening is
 * fail-closed until an owner command grants the specific miniature once.
 */
export interface MiniWidgetDemandGate {
  generation: number;
  /** Bumped whenever pending miniature work must become unable to commit. */
  wallGeneration: number;
  expiresAtMs: number;
  chatGrant: number;
  musicGrant: number;
  coverageGrant: number;
}

export type MiniWidgetKind = "chat" | "music" | "coverage";

const MINI_WIDGET_KINDS: readonly MiniWidgetKind[] = ["chat", "music", "coverage"];

const MINI_WIDGET_OPEN_ACTIONS = new Set([
  "add",
  "bring",
  "display",
  "give",
  "launch",
  "need",
  "open",
  "please",
  "pop",
  "pull",
  "put",
  "raise",
  "show",
  "want",
]);

const MINI_WIDGET_CLOSE_ACTIONS = new Set([
  "cancel",
  "close",
  "dismiss",
  "hide",
  "remove",
  "stop",
]);

const MINI_WIDGET_NEGATIONS = new Set(["dont", "never", "no", "not"]);

function nearestMiniWidgetAction(
  words: readonly string[],
  targetIndex: number,
): "open" | "close" | null {
  for (let index = targetIndex - 1; index >= 0; index -= 1) {
    const word = words[index];
    if (MINI_WIDGET_NEGATIONS.has(word)) return "close";
    if (MINI_WIDGET_CLOSE_ACTIONS.has(word)) return "close";
    if (MINI_WIDGET_OPEN_ACTIONS.has(word)) {
      return MINI_WIDGET_NEGATIONS.has(words[index - 1] ?? "") ? "close" : "open";
    }
  }
  return null;
}

function hasNearbyWidgetNoun(words: readonly string[], targetIndex: number): boolean {
  const start = Math.max(0, targetIndex - 3);
  const end = Math.min(words.length - 1, targetIndex + 3);
  for (let index = start; index <= end; index += 1) {
    if (words[index] === "widget" || words[index] === "widgets") return true;
  }
  return false;
}

/**
 * Resolve only the compact surfaces the owner explicitly requested.
 *
 * Full-screen requests such as "open Chat" deliberately return no grant.
 * Coverage actions use direct language because their runtime tools assemble a
 * miniature media wall rather than selecting the News / Media tab.
 */
export function requestedMiniWidgetKinds(text: string): MiniWidgetKind[] {
  const words = text
    .toLowerCase()
    .replace(/[’']/g, "")
    .replace(/[^a-z0-9]+/g, " ")
    .trim()
    .split(/\s+/)
    .filter(Boolean);
  const requested = new Set<MiniWidgetKind>();

  for (let index = 0; index < words.length; index += 1) {
    const word = words[index];
    const action = nearestMiniWidgetAction(words, index);
    if (action !== "open") continue;

    if (
      hasNearbyWidgetNoun(words, index)
      && ["chat", "conversation", "message", "messages"].includes(word)
    ) {
      requested.add("chat");
    }
    if (
      hasNearbyWidgetNoun(words, index)
      && ["audio", "music", "song", "spotify"].includes(word)
    ) {
      requested.add("music");
    }
    if (
      hasNearbyWidgetNoun(words, index)
      && ["article", "coverage", "headline", "headlines", "media", "news", "story", "video"].includes(word)
    ) {
      requested.add("coverage");
    }

    const previous = words[index - 1] ?? "";
    if (
      word === "coverage"
      && ["visual", "video", "more"].includes(previous)
    ) {
      requested.add("coverage");
    }
    if (word === "article" && ["open", "show", "display"].includes(words[index - 1] ?? "")) {
      requested.add("coverage");
    }
  }

  return MINI_WIDGET_KINDS.filter((kind) => requested.has(kind));
}

export function createMiniWidgetDemandGate(): MiniWidgetDemandGate {
  return {
    generation: 0,
    wallGeneration: 0,
    expiresAtMs: 0,
    chatGrant: 0,
    musicGrant: 0,
    coverageGrant: 0,
  };
}

/**
 * A wall lookup must finish before the native bridge's 30 second coverage
 * acknowledgement deadline. Once that deadline passes the runtime may retry;
 * allowing the first request to commit after that point would remount a wall
 * the retry was correctly denied permission to open.
 */
export const MINI_WIDGET_COMMIT_TTL_MS = 29_000;

export type MiniWidgetCommitToken =
  | {
      preview: false;
      ownerGeneration: number;
      wallGeneration: number;
      expiresAtMs: number;
      view: string;
    }
  | {
      /** DEV fixtures may bypass the owner grant, but remain view-bound. */
      preview: true;
      view: string;
    };

export function authorizeMiniWidgetDemand(
  gate: MiniWidgetDemandGate,
  nowMs: number,
  kinds: readonly MiniWidgetKind[],
): number {
  gate.generation += 1;
  // A newer owner command supersedes every lookup started by the previous
  // turn, even when the newer command ultimately raises no widget at all.
  gate.wallGeneration += 1;
  gate.expiresAtMs = kinds.length > 0 ? nowMs + 90_000 : 0;
  gate.chatGrant = kinds.includes("chat") ? gate.generation : 0;
  gate.musicGrant = kinds.includes("music") ? gate.generation : 0;
  gate.coverageGrant = kinds.includes("coverage") ? gate.generation : 0;
  return gate.generation;
}

export function revokeMiniWidgetDemand(
  gate: MiniWidgetDemandGate,
  generation: number,
): void {
  if (gate.generation !== generation) return;
  gate.wallGeneration += 1;
  gate.expiresAtMs = 0;
  gate.chatGrant = 0;
  gate.musicGrant = 0;
  gate.coverageGrant = 0;
}

export function consumeMiniWidgetDemand(
  gate: MiniWidgetDemandGate,
  kind: MiniWidgetKind,
  visible: boolean,
  nowMs: number,
): boolean {
  // Closing is always safe and must keep working after the grant expires.
  if (!visible) return true;
  const grantKey = kind === "chat"
    ? "chatGrant"
    : kind === "music"
      ? "musicGrant"
      : "coverageGrant";
  if (nowMs > gate.expiresAtMs || gate[grantKey] !== gate.generation) {
    return false;
  }
  // A reconnect cannot reuse the same owner turn for the same miniature.
  // Each miniature gets one grant so one explicit ask may request a composed
  // wall without allowing a reconnect to replay any of its pieces.
  gate[grantKey] = 0;
  return true;
}

/**
 * Consume the coverage grant and start one view-bound wall operation.
 * Starting a second operation invalidates the first before either can commit.
 */
export function claimMiniWidgetCommit(
  gate: MiniWidgetDemandGate,
  nowMs: number,
  view: string,
): MiniWidgetCommitToken | null {
  if (!consumeMiniWidgetDemand(gate, "coverage", true, nowMs)) return null;
  gate.wallGeneration += 1;
  return {
    preview: false,
    ownerGeneration: gate.generation,
    wallGeneration: gate.wallGeneration,
    expiresAtMs: nowMs + MINI_WIDGET_COMMIT_TTL_MS,
    view,
  };
}

/** Explicit bypass used only by the development visual-review harness. */
export function createMiniWidgetPreviewToken(view: string): MiniWidgetCommitToken {
  return { preview: true, view };
}

/** Keep one intentional view transition inside the same wall operation. */
export function retargetMiniWidgetCommit(
  token: MiniWidgetCommitToken,
  view: string,
): MiniWidgetCommitToken {
  return { ...token, view };
}

/**
 * True only while this is still the newest owner-directed wall operation and
 * the surface it belongs to still owns the screen.
 */
export function miniWidgetCommitIsCurrent(
  gate: MiniWidgetDemandGate,
  token: MiniWidgetCommitToken,
  nowMs: number,
  view: string,
): boolean {
  if (token.view !== view) return false;
  if (token.preview) return true;
  return token.ownerGeneration === gate.generation
    && token.wallGeneration === gate.wallGeneration
    && nowMs <= token.expiresAtMs;
}

/**
 * Close the wall and make every pending lookup from it permanently stale.
 * Grants are cleared as well so a timed-out bridge retry cannot remount it.
 */
export function invalidateMiniWidgetWall(gate: MiniWidgetDemandGate): void {
  gate.wallGeneration += 1;
  gate.expiresAtMs = 0;
  gate.chatGrant = 0;
  gate.musicGrant = 0;
  gate.coverageGrant = 0;
}

interface DockSpec {
  id: DockItemId;
  label: string;
  icon: DockIcon;
}

/** Fixed order, so the dock never reshuffles under the owner's cursor. */
const DOCK_ORDER: DockSpec[] = [
  { id: "clock", label: "Resting", icon: "clock" },
  { id: "chat", label: "Chat", icon: "chat" },
  { id: "camera", label: "Camera", icon: "camera" },
  { id: "map", label: "Map", icon: "map" },
  { id: "audio", label: "Audio", icon: "audio" },
];

/**
 * Product navigation. `navigation` above remains the five-slot reference
 * strip used by isolated Reel fixtures; the running app uses this complete
 * tab set so a visual crop never erases a real feature from the product.
 */
const FEATURE_TAB_ORDER: DockSpec[] = [
  { id: "clock", label: "Core / Home", icon: "clock" },
  { id: "today", label: "Today", icon: "today" },
  { id: "calendar", label: "Calendar", icon: "calendar" },
  { id: "chat", label: "Chat", icon: "chat" },
  { id: "map", label: "Map", icon: "map" },
  { id: "audio", label: "Music", icon: "audio" },
  { id: "broadcast", label: "News / Media", icon: "broadcast" },
  { id: "cortex", label: "Cortex", icon: "cortex" },
  { id: "crew", label: "Crew", icon: "crew" },
  { id: "ops", label: "Ops", icon: "ops" },
  { id: "memory", label: "Memory", icon: "memory" },
  { id: "architecture", label: "Architecture", icon: "architecture" },
  { id: "workspaces", label: "Workspaces", icon: "workspaces" },
  { id: "settings", label: "Controls", icon: "settings" },
];

/** Contextual utilities. They appear after the stable tabs only when usable. */
const ON_DEMAND_UTILITY_ORDER: DockSpec[] = [
  { id: "away_brief", label: "While You Were Away", icon: "inbox" },
  { id: "dial", label: "Tools", icon: "grid" },
];

function availabilityOf(id: DockItemId, av: DockAvailability): boolean {
  switch (id) {
    // The resting surface is always reachable; it guarantees the HUD has an
    // honest home even if every external capability is unavailable.
    case "clock":
      return true;
    case "today":
      return av.today;
    case "calendar":
      return av.calendar;
    case "ops":
      return av.ops;
    case "memory":
      return av.memory;
    case "architecture":
      return av.architecture ?? true;
    case "workspaces":
      return av.workspaces ?? true;
    case "settings":
      return av.settings;
    case "chat":
      return av.chat;
    case "camera":
      return av.camera;
    case "cortex":
      return true;
    case "broadcast":
      return av.broadcast;
    case "map":
      return av.map;
    case "away_brief":
      return av.away_brief;
    case "crew":
      return av.crew;
    case "dial":
      return av.dial;
    case "audio":
      return av.audio;
  }
}

export function buildDock(input: DockInput): DockItem[] {
  const { availability, active } = input;
  const attention = input.attention ?? {};
  const reasons = input.reasons ?? {};
  const order = input.variant === "tabs"
    ? [
        ...FEATURE_TAB_ORDER,
        ...ON_DEMAND_UTILITY_ORDER.filter((spec) =>
          availabilityOf(spec.id, availability)),
      ]
    : input.variant === "widget"
      ? DOCK_ORDER.filter((spec) => spec.id !== "map")
      : DOCK_ORDER;
  return order.map((spec) => {
    const enabled = availabilityOf(spec.id, availability);
    return {
      id: spec.id,
      label: spec.label,
      icon: spec.icon,
      active: enabled && spec.id === active,
      enabled,
      disabled_reason: enabled
        ? null
        : (reasons[spec.id] ?? "Not available right now."),
      badge: Math.max(0, attention[spec.id] ?? 0),
    };
  });
}

/** Total badge count, for mirroring onto the orb. */
export function dockAttentionTotal(items: DockItem[]): number {
  return items.reduce((sum, item) => sum + item.badge, 0);
}

/**
 * Move focus along the dock, skipping disabled widgets so keyboard and
 * gesture navigation never land somewhere unusable. Returns the same id when
 * nothing else is reachable.
 */
export function stepDock(
  items: DockItem[],
  current: DockItemId,
  delta: number,
): DockItemId {
  const usable = items.filter((i) => i.enabled);
  if (usable.length === 0) return current;
  if (usable.length === 1) return usable[0].id;
  const at = usable.findIndex((i) => i.id === current);
  const from = at === -1 ? 0 : at;
  const next = (((from + delta) % usable.length) + usable.length) % usable.length;
  return usable[next].id;
}
