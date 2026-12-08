import { describe, expect, it } from "vitest";
import {
  MAX_MAP_WIDGETS,
  MAX_WIDGETS,
  closeWidget,
  closeWidgetsOfKind,
  describeWidgets,
  interleaveByKind,
  openWidgets,
  quietSafeWidgets,
  slotCount,
  slotFor,
  withOrigins,
  type HudWidget,
} from "./hudWidgets";

const video = (id: string): HudWidget => ({
  kind: "video",
  id,
  title: `Clip ${id}`,
  streamUrl: `https://example.invalid/${id}.m3u8`,
});

const map = (id: string): HudWidget => ({
  kind: "map",
  id,
  title: `Place ${id}`,
  latitude: 51.5,
  longitude: -0.12,
});

const article = (id: string): HudWidget => ({
  kind: "article",
  id,
  title: `Story ${id}`,
  url: `https://example.invalid/${id}`,
  body: "Body text.",
});

describe("openWidgets", () => {
  it("opens several at once, newest last", () => {
    const open = openWidgets([], [video("a"), video("b"), article("c")]);
    expect(open.map((w) => w.id)).toEqual(["a", "b", "c"]);
  });

  it("replaces in place rather than duplicating the same panel", () => {
    const first = openWidgets([], [video("a"), video("b")]);
    const again = openWidgets(first, [
      { ...video("a"), title: "Refreshed" } as HudWidget,
    ]);
    expect(again).toHaveLength(2);
    // Position is held so a refreshed panel does not jump to another slot,
    // which would read as a new panel appearing.
    expect(again[0].id).toBe("a");
    expect(again[0].title).toBe("Refreshed");
  });

  it("never mutates the array it was given", () => {
    const open = openWidgets([], [video("a")]);
    const before = [...open];
    openWidgets(open, [video("b")]);
    expect(open).toEqual(before);
  });

  it("evicts the oldest past the cap rather than growing without bound", () => {
    const many = Array.from({ length: MAX_WIDGETS + 3 }, (_, i) =>
      video(`v${i}`));
    const open = openWidgets([], many);
    expect(open).toHaveLength(MAX_WIDGETS);
    // The three oldest went.
    expect(open[0].id).toBe("v3");
    expect(open.at(-1)?.id).toBe(`v${MAX_WIDGETS + 2}`);
  });

  // Every map widget is its own WebGL context, and browsers hand out a small
  // finite number before silently dropping the oldest — a failure that looks
  // like a rendering bug rather than a limit.
  it("caps the WebGL-backed kind separately", () => {
    const open = openWidgets(
      [],
      Array.from({ length: MAX_MAP_WIDGETS + 2 }, (_, i) => map(`m${i}`)),
    );
    expect(open.filter((w) => w.kind === "map")).toHaveLength(MAX_MAP_WIDGETS);
  });

  it("does not let a burst of maps evict every clip", () => {
    const withClips = openWidgets([], [video("a"), video("b")]);
    const open = openWidgets(
      withClips,
      Array.from({ length: MAX_MAP_WIDGETS + 2 }, (_, i) => map(`m${i}`)),
    );
    expect(open.filter((w) => w.kind === "video").map((w) => w.id))
      .toEqual(["a", "b"]);
    expect(open.filter((w) => w.kind === "map")).toHaveLength(MAX_MAP_WIDGETS);
  });
});

describe("interleaveByKind", () => {
  it("mixes kinds instead of grouping them", () => {
    // Slots are assigned in list order, so an ungrouped list puts every clip
    // in the first row and every article in the last — two walls, not one.
    const mixed = interleaveByKind([
      video("v1"), video("v2"), video("v3"),
      article("a1"), article("a2"),
      map("m1"),
    ]);
    expect(mixed.map((w) => w.kind)).toEqual([
      "map", "video", "article",
      "video", "article",
      "video",
    ]);
  });

  it("keeps each kind's own ranking", () => {
    const mixed = interleaveByKind([video("v1"), video("v2"), article("a1")]);
    const clips = mixed.filter((w) => w.kind === "video").map((w) => w.id);
    expect(clips).toEqual(["v1", "v2"]);
  });

  it("leads with the map, which anchors what the rest are about", () => {
    expect(interleaveByKind([article("a1"), video("v1"), map("m1")])[0].kind)
      .toBe("map");
  });

  it("is a no-op on an empty wall", () => {
    expect(interleaveByKind([])).toEqual([]);
  });
});

describe("closeWidget", () => {
  it("removes one by id and leaves the rest", () => {
    const open = openWidgets([], [video("a"), video("b"), map("c")]);
    expect(closeWidget(open, "b").map((w) => w.id)).toEqual(["a", "c"]);
  });

  it("is a no-op for an id that is not open", () => {
    const open = openWidgets([], [video("a")]);
    expect(closeWidget(open, "nope")).toHaveLength(1);
  });

  it("closes a whole kind at once", () => {
    const open = openWidgets([], [video("a"), map("b"), article("c")]);
    expect(closeWidgetsOfKind(open, "video").map((w) => w.id))
      .toEqual(["b", "c"]);
  });
});

describe("slotFor", () => {
  it("gives every panel up to the slot count a distinct position", () => {
    const seen = new Set(
      Array.from({ length: slotCount() }, (_, i) =>
        JSON.stringify(slotFor(i))),
    );
    expect(seen.size).toBe(slotCount());
  });

  it("keeps every slot clear of the bottom chrome", () => {
    // The dock sits bottom-centre, the ring bottom-right and the status tags
    // bottom-left on every surface, so no slot may reach into that band.
    for (let i = 0; i < slotCount(); i += 1) {
      const slot = slotFor(i);
      expect(slot.top + slot.height, `slot ${i}`).toBeLessThanOrEqual(94);
      expect(slot.left, `slot ${i}`).toBeGreaterThanOrEqual(0);
      expect(slot.left + slot.width, `slot ${i}`).toBeLessThanOrEqual(100);
    }
  });

  it("never overlaps two panels", () => {
    const slots = Array.from({ length: slotCount() }, (_, i) => slotFor(i));
    for (let a = 0; a < slots.length; a += 1) {
      for (let b = a + 1; b < slots.length; b += 1) {
        const overlapX =
          slots[a].left < slots[b].left + slots[b].width
          && slots[b].left < slots[a].left + slots[a].width;
        const overlapY =
          slots[a].top < slots[b].top + slots[b].height
          && slots[b].top < slots[a].top + slots[a].height;
        expect(overlapX && overlapY, `slots ${a} and ${b} overlap`).toBe(false);
      }
    }
  });

  it("wraps rather than running off the end", () => {
    expect(slotFor(slotCount())).toEqual(slotFor(0));
  });
});

describe("withOrigins", () => {
  const viewport = { width: 1600, height: 900 };
  const anchored = (id: string): HudWidget => ({
    ...video(id),
    anchor: { latitude: 51.5, longitude: -0.12 },
  });

  it("stamps the projected point on every anchored panel", () => {
    const [placed] = withOrigins(
      [anchored("a")],
      () => ({ x: 420, y: 260 }),
      viewport,
    );
    expect(placed.origin).toEqual({ x: 420, y: 260 });
  });

  // Fail closed: a panel with nowhere confirmed keeps the plain entrance
  // rather than being launched out of a guess.
  it("leaves an unanchored panel alone", () => {
    const [placed] = withOrigins([video("a")], () => ({ x: 1, y: 2 }), viewport);
    expect(placed.origin).toBeUndefined();
  });

  it("leaves a panel alone when no camera can place it", () => {
    const [placed] = withOrigins([anchored("a")], () => null, viewport);
    expect(placed.origin).toBeUndefined();
  });

  // A place off the edge of the frame projects tens of thousands of pixels
  // out, which animates as a panel arriving from nowhere at an impossible
  // speed. Clamped, it still points the right way.
  it("clamps a point outside the frame to the frame", () => {
    const [placed] = withOrigins(
      [anchored("a")],
      () => ({ x: -48_000, y: 91_000 }),
      viewport,
    );
    expect(placed.origin).toEqual({ x: 0, y: 900 });
  });

  // NaN says nothing about direction, so it lands in the middle; an infinity
  // says "that way, a long way", which the clamp reads correctly.
  it("centres on NaN and clamps an infinity", () => {
    const [placed] = withOrigins(
      [anchored("a")],
      () => ({ x: Number.NaN, y: Number.POSITIVE_INFINITY }),
      viewport,
    );
    expect(placed.origin).toEqual({ x: 800, y: 900 });
  });

  it("does not mutate what it was given", () => {
    const input = anchored("a");
    withOrigins([input], () => ({ x: 5, y: 6 }), viewport);
    expect(input.origin).toBeUndefined();
  });
});

describe("quietSafeWidgets", () => {
  const wall = [video("a"), map("b"), article("c"), video("d")];

  it("opens the whole wall outside the quiet period", () => {
    expect(quietSafeWidgets(wall, true)).toEqual(wall);
  });

  // The silent panels survive on the same reasoning that keeps the breaking
  // news banner up while its spoken line waits: it is the noise and the
  // moving light that a dark room must not be given, not the information.
  it("holds back only the footage during the quiet period", () => {
    expect(quietSafeWidgets(wall, false).map((w) => w.id)).toEqual(["b", "c"]);
  });

  it("returns a fresh array either way", () => {
    expect(quietSafeWidgets(wall, true)).not.toBe(wall);
  });
});

describe("describeWidgets", () => {
  it("counts honestly rather than saying 'some'", () => {
    expect(describeWidgets([])).toBe("No panels open.");
    expect(describeWidgets([video("a")])).toBe("1 clip on screen.");
    expect(describeWidgets([video("a"), video("b")]))
      .toBe("2 clips on screen.");
    expect(describeWidgets([video("a"), map("b"), article("c")]))
      .toBe("1 clip, 1 map and 1 article on screen.");
  });
});

// ── the picture panel and the live badge ──────────────────────────────────
//
// The owner asked for the wall to carry "articles, live streams, news
// videos/headlines, images, etc." Two of those were missing entirely: there
// was no image kind at all, and a rolling channel was indistinguishable from
// a two-minute clip because nothing carried the distinction.

const picture = (id: string): HudWidget => ({
  kind: "image",
  id,
  title: `Picture ${id}`,
  imageUrl: `https://example.invalid/${id}.jpg`,
});

const liveChannel = (id: string): HudWidget => ({
  kind: "video",
  id,
  title: `Channel ${id}`,
  streamUrl: `https://example.invalid/${id}.m3u8`,
  live: true,
});

describe("image panels", () => {
  it("mixes into the wall rather than clumping at one end", () => {
    // Slots are assigned in list order, so a wall segregated by type reads as
    // two walls. The picture has to land in the first row alongside the map
    // and the clip.
    const mixed = interleaveByKind([
      article("a1"), article("a2"),
      picture("p1"), picture("p2"),
      map("m1"),
      video("v1"),
    ]);
    expect(mixed.slice(0, 4).map((w) => w.kind))
      .toEqual(["map", "video", "image", "article"]);
  });

  it("is counted by name when Eevee says what is on screen", () => {
    expect(describeWidgets([picture("p1")])).toBe("1 picture on screen.");
    expect(describeWidgets([video("v"), picture("p1"), picture("p2")]))
      .toBe("1 clip and 2 pictures on screen.");
  });

  it("survives the quiet period, because a still lights nothing", () => {
    // Same reasoning as the map and the article: it is the moving light and
    // the sound a dark room must not be given, not the information.
    const wall = [video("v"), picture("p"), map("m")];
    expect(quietSafeWidgets(wall, false).map((w) => w.id)).toEqual(["p", "m"]);
  });
});

describe("live channel panels", () => {
  it("is held back at night like any other footage", () => {
    // A rolling news channel is the loudest thing the wall can open.
    expect(quietSafeWidgets([liveChannel("live"), picture("p")], false)
      .map((w) => w.id)).toEqual(["p"]);
  });

  it("replaces rather than duplicates when the same channel re-resolves", () => {
    const open = openWidgets([], [liveChannel("live-sky")]);
    const again = openWidgets(open, [liveChannel("live-sky")]);
    expect(again).toHaveLength(1);
  });
});
