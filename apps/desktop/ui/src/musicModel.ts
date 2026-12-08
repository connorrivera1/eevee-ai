/*
 * The audio widget's model.
 *
 * Everything here is a projection of what the player actually answered. The
 * engine is `eevee_runtime::media` + `media_control` (AppleScript against
 * Spotify / Apple Music, never launching one that is not already running);
 * this file only decides how its answer reads.
 *
 * The rule this module exists to enforce: **the panel never says a track is
 * playing because it just sent "play".** `media_control` reads the player back
 * after every action for exactly that reason, and the reading below is built
 * from that read-back, never from the request. A transport that reports its
 * own intent is the same class of lie as a cached headline shown as fresh.
 */

/** The five things the runtime will accept. Parsed into an enum on that side. */
export type MusicAction = "playpause" | "next" | "previous" | "repeat" | "now_playing";

export interface MusicReading {
  /** "Spotify" | "Music" — whichever the runtime chose. Null when none. */
  player: string | null;
  /** Backward-compatible spoken track line, already joined with its artist. */
  track: string | null;
  /** Structured player metadata used by the Reel transport. */
  title: string | null;
  artist: string | null;
  durationSeconds: number | null;
  positionSeconds: number | null;
  artworkUrl: string | null;
  repeatState: "off" | "one" | "all" | null;
  playing: boolean;
  /**
   * Why there is nothing to show, in the runtime's own words. Null when the
   * reading is real. This is never filled in locally: a refusal the owner can
   * act on ("nothing is open") and one he cannot ("the player did not answer")
   * are different facts, and inventing either would defeat the point.
   */
  absence: string | null;
  /** The refusal code, so a caller can tell those kinds of nothing apart. */
  code: string | null;
}

export const NOTHING_YET: MusicReading = {
  player: null,
  track: null,
  title: null,
  artist: null,
  durationSeconds: null,
  positionSeconds: null,
  artworkUrl: null,
  repeatState: null,
  playing: false,
  absence: null,
  code: null,
};

const text = (value: unknown): string | null => {
  if (typeof value !== "string") return null;
  const trimmed = value.trim();
  return trimmed === "" ? null : trimmed;
};

const nonNegativeNumber = (value: unknown): number | null =>
  typeof value === "number" && Number.isFinite(value) && value >= 0 ? value : null;

const httpUrl = (value: unknown): string | null => {
  const candidate = text(value);
  if (candidate === null) return null;
  try {
    const parsed = new URL(candidate);
    return parsed.protocol === "https:" || parsed.protocol === "http:" ? candidate : null;
  } catch {
    return null;
  }
};

const repeatState = (value: unknown): MusicReading["repeatState"] =>
  value === "off" || value === "one" || value === "all" ? value : null;

/**
 * Turn whatever the command returned into a reading.
 *
 * Deliberately total: the boundary is `unknown` because a Tauri command can
 * answer with anything, and a malformed payload must degrade to an honest
 * absence rather than throw inside a render.
 */
export function readMediaResponse(payload: unknown): MusicReading {
  if (payload === null || typeof payload !== "object") {
    return { ...NOTHING_YET, absence: "The music app did not answer.", code: "media_no_answer" };
  }
  const record = payload as Record<string, unknown>;

  if (record.refused === true) {
    return {
      ...NOTHING_YET,
      absence: text(record.message) ?? "That could not be done to the music.",
      code: text(record.code) ?? "media_refused",
    };
  }

  return {
    player: text(record.player),
    // `now_playing` is absent rather than empty when the player named no
    // track — see the note where the payload is built. Absent stays null here
    // rather than becoming "Unknown track".
    track: text(record.now_playing),
    title: text(record.track_name),
    artist: text(record.artist),
    durationSeconds: nonNegativeNumber(record.duration_seconds),
    positionSeconds: nonNegativeNumber(record.position_seconds),
    artworkUrl: httpUrl(record.artwork_url),
    repeatState: repeatState(record.repeat_state),
    playing: record.playing === true,
    absence: null,
    code: null,
  };
}

/**
 * The transport caption. Says what is true and stops — there is no "Ready" or
 * "Idle" state, because both would be claims about a player nobody has asked.
 */
export function describeTransport(reading: MusicReading): string {
  if (reading.absence !== null) return reading.absence;
  if (reading.player === null) return "Nothing has been asked of the music yet.";
  if (reading.track === null) {
    return reading.playing
      ? `${reading.player} is playing something it did not name.`
      : `${reading.player} is open and paused.`;
  }
  return reading.playing ? `Playing in ${reading.player}.` : `Paused in ${reading.player}.`;
}

/**
 * Whether the transport controls should be live.
 *
 * Disabled while a request is in flight so a double-press cannot queue two
 * skips, and disabled when the last answer was `no_player_running` — pressing
 * next again cannot fix "nothing is open", and offering it as though it might
 * is the dock's original sin repeated one level down.
 *
 * `nothing_is_playing` deliberately stays ENABLED: both players are shut is a
 * different situation from open-but-paused, and play is exactly the thing that
 * fixes the second one.
 */
export function transportEnabled(reading: MusicReading, busy: boolean): boolean {
  if (busy) return false;
  return reading.code !== "no_player_running";
}
