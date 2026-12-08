import { describe, expect, it } from "vitest";
import {
  NOTHING_YET,
  describeTransport,
  readMediaResponse,
  transportEnabled,
} from "./musicModel";

describe("readMediaResponse", () => {
  it("reads the player's own read-back", () => {
    const reading = readMediaResponse({
      status: "done",
      action: "playpause",
      player: "Spotify",
      playing: true,
      now_playing: "Thunderstruck — AC/DC",
      track_name: "Thunderstruck",
      artist: "AC/DC",
      duration_seconds: 292.4,
      position_seconds: 124.8,
      artwork_url: "https://i.scdn.co/image/fixture",
      repeat_state: "all",
    });
    expect(reading).toEqual({
      player: "Spotify",
      track: "Thunderstruck — AC/DC",
      title: "Thunderstruck",
      artist: "AC/DC",
      durationSeconds: 292.4,
      positionSeconds: 124.8,
      artworkUrl: "https://i.scdn.co/image/fixture",
      repeatState: "all",
      playing: true,
      absence: null,
      code: null,
    });
  });

  it("keeps a refusal as a refusal, with the code that says which nothing it is", () => {
    const reading = readMediaResponse({
      refused: true,
      code: "no_player_running",
      message: "Nothing is open to control — Music and Spotify are both shut.",
    });
    expect(reading.absence).toBe(
      "Nothing is open to control — Music and Spotify are both shut.",
    );
    expect(reading.code).toBe("no_player_running");
    expect(reading.playing).toBe(false);
  });

  it("never invents a track name when the player named none", () => {
    // `now_playing` is absent — not empty — when the player did not answer.
    const reading = readMediaResponse({ player: "Music", playing: true });
    expect(reading.track).toBeNull();
    expect(reading.player).toBe("Music");
  });

  it("degrades to an honest absence rather than throwing on a malformed payload", () => {
    // The command boundary is `unknown`; a throw here would take down a render.
    for (const payload of [null, undefined, 7, "done", []]) {
      expect(() => readMediaResponse(payload)).not.toThrow();
    }
    expect(readMediaResponse(null).absence).not.toBeNull();
  });

  it("drops malformed player metadata instead of sending it into styles or progress math", () => {
    const reading = readMediaResponse({
      player: "Spotify",
      track_name: "Safe title",
      duration_seconds: Number.POSITIVE_INFINITY,
      position_seconds: -1,
      artwork_url: "file:///tmp/private-art",
      repeat_state: "forever",
    });

    expect(reading.title).toBe("Safe title");
    expect(reading.durationSeconds).toBeNull();
    expect(reading.positionSeconds).toBeNull();
    expect(reading.artworkUrl).toBeNull();
    expect(reading.repeatState).toBeNull();
  });
});

describe("describeTransport", () => {
  it("says nothing has been asked before anything has been", () => {
    expect(describeTransport(NOTHING_YET)).toBe(
      "Nothing has been asked of the music yet.",
    );
  });

  it("reports paused as paused, so pressing play cannot make the caption lie", () => {
    const reading = readMediaResponse({
      player: "Music",
      playing: false,
      now_playing: "Redbone — Childish Gambino",
    });
    expect(describeTransport(reading)).toBe("Paused in Music.");
  });

  it("admits when an open player would not name its track", () => {
    const reading = readMediaResponse({ player: "Spotify", playing: true });
    expect(describeTransport(reading)).toBe(
      "Spotify is playing something it did not name.",
    );
  });

  it("surfaces the refusal itself rather than a generic failure", () => {
    const reading = readMediaResponse({
      refused: true,
      code: "nothing_is_playing",
      message: "Nothing is playing right now.",
    });
    expect(describeTransport(reading)).toBe("Nothing is playing right now.");
  });
});

describe("transportEnabled", () => {
  it("is dead while a request is in flight, so a double press cannot queue two skips", () => {
    expect(transportEnabled(NOTHING_YET, true)).toBe(false);
  });

  it("stays dead when both players are shut — pressing next cannot fix that", () => {
    const shut = readMediaResponse({ refused: true, code: "no_player_running", message: "…" });
    expect(transportEnabled(shut, false)).toBe(false);
  });

  it("stays LIVE when a player is open but silent — play is exactly the fix", () => {
    const silent = readMediaResponse({
      refused: true,
      code: "nothing_is_playing",
      message: "Nothing is playing right now.",
    });
    expect(transportEnabled(silent, false)).toBe(true);
  });
});
