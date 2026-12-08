// NOT WIRED. Nothing imports this module outside its own test.
//
// The paging HUD it describes was superseded by the JARVIS HUD rebuild
// ("Rebuild the HUD to the reel frames, unify the Eevee ring, prune dead
// code"), which shows one composed surface rather than a set of pages with a
// dot row. `resolveScenes`, `advanceScene`, `sceneDots`, `shouldAutoAdvance`
// and `reconcileCurrent` are all correct, all tested, and drive nothing.
//
// Left in place because the honesty rule below is a good one and the code is
// the clearest statement of it. Said out loud because a reader finding a
// complete, well-tested scene engine reasonably assumes the HUD pages — it
// does not.

// HUD scene paging — the row of dots along the bottom of the reel's HUD.
//
// The reference HUD is not one screen. It pages between a small set of full
// surfaces (broadcast, map, resting clock, return brief) and marks the set
// with a dot row. This module owns which scenes currently exist, which one is
// showing, and when to move on.
//
// Honesty rule: a scene is only listed when it genuinely has something to
// show. An empty scene is never given a dot, because a dot the owner can page
// to and find blank is a lie about the system's state.

export type HudSceneId = "broadcast" | "map" | "clock" | "away_brief";

export interface HudScene {
  id: HudSceneId;
  /** Short uppercase label for the indicator's tooltip / a11y name. */
  label: string;
  /** True when this scene is asking for the owner's attention. */
  needs_owner: boolean;
}

export interface HudSceneAvailability {
  /** Ambient news, market or media content is present. */
  broadcast: boolean;
  /** A geographic/route presentation is currently bound. */
  map: boolean;
  /** A return brief is pending presentation. */
  away_brief: boolean;
  /** Anything needing the owner, which pins paging. */
  attention: boolean;
}

/** Dwell time on a scene before auto-advance. */
export const SCENE_DWELL_MS = 14_000;

const LABELS: Record<HudSceneId, string> = {
  broadcast: "Broadcast",
  map: "Map",
  clock: "Resting",
  away_brief: "While you were away",
};

/**
 * Resolve the ordered scene list. `clock` is always last and always present:
 * it is the honest resting surface and guarantees the HUD is never empty.
 */
export function resolveScenes(av: HudSceneAvailability): HudScene[] {
  const scenes: HudScene[] = [];
  if (av.away_brief) {
    scenes.push({ id: "away_brief", label: LABELS.away_brief, needs_owner: av.attention });
  }
  if (av.broadcast) {
    scenes.push({ id: "broadcast", label: LABELS.broadcast, needs_owner: false });
  }
  if (av.map) {
    scenes.push({ id: "map", label: LABELS.map, needs_owner: false });
  }
  scenes.push({ id: "clock", label: LABELS.clock, needs_owner: false });
  return scenes;
}

/** Index of `current` in `scenes`, or 0 when it is no longer available. */
export function sceneIndex(scenes: HudScene[], current: HudSceneId): number {
  const i = scenes.findIndex((s) => s.id === current);
  return i === -1 ? 0 : i;
}

/**
 * Move by `delta` with wraparound. Returns the same id when there is only one
 * scene, so a caller can cheaply detect "paging is a no-op right now".
 */
export function advanceScene(
  scenes: HudScene[],
  current: HudSceneId,
  delta: number,
): HudSceneId {
  if (scenes.length === 0) return "clock";
  if (scenes.length === 1) return scenes[0].id;
  const i = sceneIndex(scenes, current);
  const next = (((i + delta) % scenes.length) + scenes.length) % scenes.length;
  return scenes[next].id;
}

/**
 * Auto-advance is a convenience, never a hijack: it stops entirely while any
 * scene needs the owner, so the HUD cannot page away from something that is
 * blocking them.
 */
export function shouldAutoAdvance(
  nowMs: number,
  lastChangeMs: number,
  scenes: HudScene[],
  dwellMs: number = SCENE_DWELL_MS,
): boolean {
  if (scenes.length < 2) return false;
  if (scenes.some((s) => s.needs_owner)) return false;
  return nowMs - lastChangeMs >= dwellMs;
}

export interface SceneDot {
  id: HudSceneId;
  label: string;
  active: boolean;
  needs_owner: boolean;
}

/** View model for the dot row. Empty when there is nothing to page between. */
export function sceneDots(scenes: HudScene[], current: HudSceneId): SceneDot[] {
  if (scenes.length < 2) return [];
  return scenes.map((s) => ({
    id: s.id,
    label: s.label,
    active: s.id === current,
    needs_owner: s.needs_owner,
  }));
}

/**
 * When a scene the owner is on disappears (its data went offline), fall back
 * rather than render a dead surface.
 */
export function reconcileCurrent(
  scenes: HudScene[],
  current: HudSceneId,
): HudSceneId {
  return scenes.some((s) => s.id === current) ? current : (scenes[0]?.id ?? "clock");
}
