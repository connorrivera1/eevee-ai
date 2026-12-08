import { describe, expect, it } from "vitest";
import { parsePlacesSurface, pinsFromPlaces, venueSubtitle } from "./placesSurface";
import type { FoundPlace } from "./placesSurface";

const KIZUKI: FoundPlace = {
  name: "Kizuki Ramen",
  address: "1400 Broadway, Seattle",
  rating: 4.6,
  rating_count: 1204,
  rating_phrase: "4.6 from 1204",
  open_now: true,
  latitude: 47.6142,
  longitude: -122.3201,
  detail: { opening_hours_text: "Mo-Su 11:00-02:00" },
};

describe("venueSubtitle", () => {
  it("leads with whether it is open, which is why he asked", () => {
    expect(venueSubtitle(KIZUKI)).toBe("Open now · Mo-Su 11:00-02:00 · ★ 4.6 from 1204");
  });

  it("says nothing about opening when the provider did not say", () => {
    // Not "Closed". Absent and closed are different, and only one of them
    // sends him across town for nothing.
    const unknown = venueSubtitle({ ...KIZUKI, open_now: null });
    expect(unknown).toBe("Mo-Su 11:00-02:00 · ★ 4.6 from 1204");
    expect(venueSubtitle({ ...KIZUKI, open_now: undefined })).toBe(unknown);
  });

  it("reports closed when the provider actually said so", () => {
    expect(venueSubtitle({ ...KIZUKI, open_now: false })).toContain("Closed");
  });

  it("passes the hours expression through exactly as written", () => {
    // Never parsed. "Mo-Su 11:00-02:00" means it closes at 2am *tomorrow*, and
    // a half-implementation that renders "closes at 2am today" is worse than
    // showing the owner the raw expression.
    const odd = "Mo-Th 17:00-23:00; Fr-Sa 17:00-01:00; PH off";
    expect(venueSubtitle({ ...KIZUKI, detail: { opening_hours_text: odd } }))
      .toContain(odd);
  });

  it("stays silent rather than calling an unrated place unrated", () => {
    expect(venueSubtitle({ name: "Somewhere" })).toBeNull();
  });

  it("falls back to the bare rating when no phrase was supplied", () => {
    expect(venueSubtitle({ name: "X", rating: 4.25, rating_phrase: null }))
      .toBe("★ 4.3");
  });
});

describe("pinsFromPlaces", () => {
  it("pins a located venue at exact precision", () => {
    const [pin] = pinsFromPlaces([KIZUKI]);
    expect(pin.label).toBe("Kizuki Ramen");
    expect(pin.place_name).toBe("1400 Broadway, Seattle");
    expect(pin.latitude).toBeCloseTo(47.6142);
    // The coordinate is the venue's own, not a geocoded stand-in for its name.
    expect(pin.precision).toBe("venue");
  });

  it("drops a result the provider never located", () => {
    // 0,0 is in the Gulf of Guinea. A confidently wrong pin is worse than none.
    expect(pinsFromPlaces([{ name: "Somewhere" }])).toEqual([]);
    expect(pinsFromPlaces([{ name: "X", latitude: 47.6, longitude: null }])).toEqual([]);
  });

  it("refuses a coordinate outside the world rather than clamping it", () => {
    // Clamping would invent a location; the honest answer is no pin.
    expect(pinsFromPlaces([{ ...KIZUKI, latitude: 470.6 }])).toEqual([]);
    expect(pinsFromPlaces([{ ...KIZUKI, longitude: -1220.3 }])).toEqual([]);
  });

  it("refuses a nameless result", () => {
    expect(pinsFromPlaces([{ ...KIZUKI, name: "   " }])).toEqual([]);
  });

  it("keeps the located ones when only some resolved", () => {
    const pins = pinsFromPlaces([{ name: "Unlocated" }, KIZUKI]);
    expect(pins).toHaveLength(1);
    expect(pins[0].label).toBe("Kizuki Ramen");
  });

  it("gives every pin a distinct id, even for a repeated name", () => {
    const pins = pinsFromPlaces([KIZUKI, { ...KIZUKI, latitude: 47.62 }]);
    expect(new Set(pins.map((pin) => pin.id)).size).toBe(2);
  });

  it("falls back to the name when there is no address to point at", () => {
    const [pin] = pinsFromPlaces([{ ...KIZUKI, address: null }]);
    expect(pin.place_name).toBe("Kizuki Ramen");
  });
});

describe("parsePlacesSurface", () => {
  it("reads a well-formed payload", () => {
    const surface = parsePlacesSurface({ query: "ramen", places: [KIZUKI] });
    expect(surface?.query).toBe("ramen");
    expect(surface?.places).toHaveLength(1);
  });

  it("returns null rather than throwing on anything unusable", () => {
    // This runs inside an event listener, where a thrown exception has nowhere
    // to go. A version skew between a running app and a reloaded window is
    // ordinary; the failure should be "no map", not a broken listener.
    for (const payload of [null, undefined, 42, "places", {}, { places: [] }, { places: "no" }]) {
      expect(parsePlacesSurface(payload)).toBeNull();
    }
  });

  it("discards entries that are not places", () => {
    expect(parsePlacesSurface({ places: [null, 7, { noName: true }] })).toBeNull();
    const mixed = parsePlacesSurface({ places: [KIZUKI, null] });
    expect(mixed?.places).toHaveLength(1);
  });
});
