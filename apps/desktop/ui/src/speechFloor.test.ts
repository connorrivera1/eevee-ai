import { describe, expect, it } from "vitest";
import { CLAIM_TIMEOUT_MS, createSpeechFloor } from "./speechFloor";

describe("the speech floor", () => {
  it("lets exactly one unprompted line through on launch", () => {
    // The owner's report: "she's speaking over herself like three times
    // everytime I open up the app." Four sources fire in the same tick, before
    // any of them has produced audio.
    const floor = createSpeechFloor();
    const now = 1_000;
    expect(floor.claim("greeting", now)).toBe(true);
    expect(floor.claim("owner-returned", now)).toBe(false);
    expect(floor.claim("care-nudge", now)).toBe(false);
    expect(floor.claim("work-noticed", now)).toBe(false);
    expect(floor.heldBy(now)).toBe("greeting");
  });

  it("frees the floor when the turn finishes", () => {
    const floor = createSpeechFloor();
    expect(floor.claim("greeting", 0)).toBe(true);
    floor.release();
    expect(floor.heldBy(0)).toBeNull();
    expect(floor.claim("care-nudge", 10)).toBe(true);
  });

  it("never goes permanently silent if a turn dies without releasing", () => {
    // The failure this must not have. A claim released only by a completed
    // turn leaks the first time one errors, and a leaked claim means every
    // unprompted line is dropped forever — worse than the bug it fixes.
    const floor = createSpeechFloor();
    expect(floor.claim("greeting", 0)).toBe(true);
    expect(floor.claim("care-nudge", CLAIM_TIMEOUT_MS - 1)).toBe(false);
    expect(floor.claim("care-nudge", CLAIM_TIMEOUT_MS)).toBe(true);
  });

  it("reports an expired claim as free rather than as held", () => {
    const floor = createSpeechFloor();
    floor.claim("work-noticed", 0);
    expect(floor.heldBy(CLAIM_TIMEOUT_MS - 1)).toBe("work-noticed");
    expect(floor.heldBy(CLAIM_TIMEOUT_MS)).toBeNull();
  });

  it("releasing when nothing is held is harmless", () => {
    const floor = createSpeechFloor();
    floor.release();
    floor.release();
    expect(floor.claim("greeting", 5)).toBe(true);
  });

  it("holds long enough for a real spoken line", () => {
    // Two sentences of speech is a few seconds; the window has to cover that
    // without being long enough for the owner to notice her going quiet.
    expect(CLAIM_TIMEOUT_MS).toBeGreaterThanOrEqual(10_000);
    expect(CLAIM_TIMEOUT_MS).toBeLessThanOrEqual(45_000);
  });
});

describe("preemption", () => {
  it("lets a line he asked for cut in", () => {
    // His request outranks anything she volunteered. Dropping a briefing he
    // just asked for because a care nudge is mid-sentence would be worse than
    // the overlap this whole module exists to stop.
    const floor = createSpeechFloor();
    expect(floor.claim("care-nudge", 0)).toBe(true);
    expect(floor.claim("requested", 100, true)).toBe(true);
    expect(floor.heldBy(100)).toBe("requested");
  });

  it("still refuses one unprompted line to another", () => {
    const floor = createSpeechFloor();
    expect(floor.claim("greeting", 0)).toBe(true);
    expect(floor.claim("ambient-news", 50)).toBe(false);
    expect(floor.claim("night-summary", 50)).toBe(false);
  });
});
