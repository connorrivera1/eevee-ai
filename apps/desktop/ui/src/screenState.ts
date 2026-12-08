/**
 * What is actually on screen, in a form the model can be told.
 *
 * # The bug this exists for
 *
 * The owner asked for a Fox News livestream. The intent router opened it, the
 * pane played it, the chyron read LIVENOW FROM FOX — and in the same window
 * Eevee told him *"Nothing's open yet — I never got a target from you, so
 * there's no stream to vouch for"*, and then *"Blocked at your end — the open
 * was denied, so nothing launched."*
 *
 * Both sentences were honest and both were wrong, because the model had no way
 * to know. Surfaces are raised by the UI's own intent router, which never
 * reports back; the only context the model receives comes from the Rust
 * runtime, which does not know what the webview is drawing. So Eevee was
 * reasoning about a screen she could not see, and confidently contradicted it.
 *
 * Anything that can raise a surface has to be able to say so afterwards. This
 * module is the sentence that says it.
 *
 * # Facts, never instructions
 *
 * The channel name and the headline are third-party text — a newsroom wrote
 * them. They travel in the same "facts only" block as the rest of the runtime
 * context and are never presented as something to act on.
 */

/**
 * The surfaces the HUD can be showing.
 *
 * `composed` is a view Eevee built herself out of primitives. It belongs here
 * for the reason every other surface does: this is what she is told is on his
 * screen, and a surface she cannot see she is showing is one she will describe
 * wrongly a moment later.
 */
export type ScreenSurface =
  | "sentinel"
  | "hub"
  | "today"
  | "calendar"
  | "news"
  | "cortex"
  | "map"
  | "camera"
  | "chat"
  | "crew"
  | "ops"
  | "memory"
  | "architecture"
  | "workspaces"
  | "settings"
  | "composed"
  | "audio";

export interface ScreenState {
  surface: ScreenSurface;
  /** The network on the media wall, when one is tuned and playing. */
  liveChannel?: string | null;
  /** What the map is centred on, when it is up. */
  mapPlace?: string | null;
  /** Marks currently on the map. */
  pinCount?: number;
  /** The headline of the clip in the story pane, when one is playing. */
  playingClip?: string | null;
}

/** How the surface itself reads in a sentence. */
const SURFACE_PHRASE: Record<ScreenSurface, string> = {
  sentinel: "the idle face",
  hub: "the hub",
  today: "the Today plan",
  calendar: "his calendar",
  news: "the media wall",
  cortex: "the cortex view",
  map: "the map",
  camera: "the local camera view",
  chat: "the full-screen chat",
  crew: "the Crew activity view",
  ops: "the agents board",
  memory: "the memory room",
  architecture: "the architecture workspace",
  workspaces: "the capability workspaces",
  settings: "the controls panel",
  composed: "a view you built for him",
  audio: "the audio transport",
};

/**
 * One line describing the screen, or `null` when there is nothing worth saying.
 *
 * Returns `null` rather than "the idle face is showing" for the resting state,
 * because a line in every prompt that says nothing happened is noise the model
 * has to read past on every turn — and the resting face is the absence of a
 * surface, not a surface.
 */
export function describeScreen(state: ScreenState | null | undefined): string | null {
  if (!state) return null;
  const parts: string[] = [];

  if (state.liveChannel) {
    // First, because it is the one the owner is most likely to ask about and
    // the one Eevee most recently got wrong.
    parts.push(`a live ${state.liveChannel} stream is playing on the media wall`);
  } else if (state.surface === "news") {
    parts.push("the media wall is up with no live stream tuned");
  }

  if (state.surface === "map") {
    const place = state.mapPlace?.trim();
    parts.push(place ? `the map is showing ${place}` : "the map is up");
    if (state.pinCount && state.pinCount > 0) {
      parts.push(`${state.pinCount} ${state.pinCount === 1 ? "mark" : "marks"} on it`);
    }
  }

  if (state.playingClip?.trim()) {
    parts.push(`a clip is playing: ${state.playingClip.trim()}`);
  }

  if (parts.length === 0) {
    // Nothing raised. Say so only when he is somewhere other than the resting
    // face, so "nothing is on screen" is available when it is actually a fact
    // about a view rather than about idleness.
    if (state.surface === "sentinel") return null;
    return `On screen right now: ${SURFACE_PHRASE[state.surface]}.`;
  }
  return `On screen right now: ${parts.join(", ")}.`;
}

/**
 * The block appended to a turn prompt.
 *
 * Empty string when there is nothing to report, so callers can concatenate
 * unconditionally.
 */
export function screenStateBlock(state: ScreenState | null | undefined): string {
  const line = describeScreen(state);
  if (line === null) return "";
  return (
    `${line}\n`
    + "This is what the owner can see. Do not tell him something is closed, "
    + "unavailable, or was never opened when it is listed here.\n\n"
  );
}
