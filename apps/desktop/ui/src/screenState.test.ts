import { describe, expect, it } from "vitest";
import { describeScreen, screenStateBlock } from "./screenState";

describe("describeScreen", () => {
  it("reports a live stream that is playing", () => {
    // The exact situation Eevee got wrong: Fox News was on the wall, and she
    // said "Nothing's open yet — I never got a target from you".
    const line = describeScreen({ surface: "news", liveChannel: "Fox News" });
    expect(line).toContain("live Fox News stream is playing");
  });

  it("distinguishes the wall being up from a stream being tuned", () => {
    expect(describeScreen({ surface: "news", liveChannel: null }))
      .toContain("no live stream tuned");
  });

  it("says where the map is", () => {
    const line = describeScreen({ surface: "map", mapPlace: "Nairobi, Kenya" });
    expect(line).toContain("map is showing Nairobi, Kenya");
  });

  it("counts marks on the map, with the right plural", () => {
    expect(describeScreen({ surface: "map", mapPlace: "Seattle", pinCount: 1 }))
      .toContain("1 mark on it");
    expect(describeScreen({ surface: "map", mapPlace: "Seattle", pinCount: 4 }))
      .toContain("4 marks on it");
  });

  it("omits the mark count when there are none", () => {
    expect(describeScreen({ surface: "map", mapPlace: "Seattle", pinCount: 0 }))
      .not.toContain("mark");
  });

  it("names a clip that is playing", () => {
    expect(describeScreen({ surface: "news", playingClip: "Flooding in Kenya" }))
      .toContain("Flooding in Kenya");
  });

  it("says nothing at all about the resting face", () => {
    // A line in every prompt that reports nothing is noise the model reads past
    // on every turn — and the idle face is the absence of a surface.
    expect(describeScreen({ surface: "sentinel" })).toBeNull();
    expect(screenStateBlock({ surface: "sentinel" })).toBe("");
  });

  it("still reports a raised surface that has nothing in it", () => {
    expect(describeScreen({ surface: "cortex" })).toContain("cortex view");
    expect(describeScreen({ surface: "chat" })).toContain("full-screen chat");
    expect(describeScreen({ surface: "crew" })).toContain("Crew activity view");
  });

  it("tolerates missing state", () => {
    expect(describeScreen(null)).toBeNull();
    expect(describeScreen(undefined)).toBeNull();
    expect(screenStateBlock(null)).toBe("");
  });

  it("combines a stream and a map when both are true", () => {
    const line = describeScreen({
      surface: "map",
      liveChannel: "Sky News",
      mapPlace: "Kyiv",
      pinCount: 2,
    });
    expect(line).toContain("Sky News");
    expect(line).toContain("Kyiv");
    expect(line).toContain("2 marks");
  });
});

describe("screenStateBlock", () => {
  it("forbids the contradiction that caused this module to exist", () => {
    const block = screenStateBlock({ surface: "news", liveChannel: "Fox News" });
    expect(block).toContain("Do not tell him something is closed");
    expect(block).toContain("Fox News");
  });

  it("ends with a blank line so it can be concatenated", () => {
    expect(screenStateBlock({ surface: "news", liveChannel: "Fox News" })).toMatch(/\n\n$/u);
  });
});
