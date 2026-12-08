import { describe, expect, it } from "vitest";
import { createResponseLatch, RESPONSE_STUCK_AFTER_MS } from "./responseLatch";

describe("createResponseLatch", () => {
  it("is held from the moment we ASK, not when the server answers", () => {
    // The whole bug, in one assertion. The old guard was raised by the server's
    // `response.created` echo, so between our request and that echo it read
    // false and a second unprompted line went out. The owner heard that as her
    // talking over herself, every single wake.
    const latch = createResponseLatch();
    expect(latch.claim(0)).toBe(true);
    // Same instant — no round-trip has happened, nothing has been confirmed.
    expect(latch.claim(0)).toBe(false);
    expect(latch.active).toBe(true);
  });

  it("refuses every further claim until the response ends", () => {
    const latch = createResponseLatch();
    latch.claim(0);
    expect(latch.claim(1_000)).toBe(false);
    expect(latch.claim(30_000)).toBe(false);
    latch.release();
    expect(latch.claim(31_000)).toBe(true);
  });

  it("treats the server's echo as confirmation, never as a new response", () => {
    // `confirm` must not be a claim. If it were, handling `response.created`
    // would open another response, whose echo would open another.
    const latch = createResponseLatch();
    latch.claim(0);
    latch.confirm(500);
    expect(latch.active).toBe(true);
    expect(latch.claim(600)).toBe(false);
  });

  it("latches a response the server opened on its own", () => {
    const latch = createResponseLatch();
    latch.confirm(0);
    expect(latch.active).toBe(true);
    expect(latch.claim(10)).toBe(false);
  });

  // ── the silence guarantees ───────────────────────────────────────────
  // A latch that sticks does not make her overlap, it makes her mute. These
  // are the tests that matter most: being silent is the worse failure, and
  // it is the one an optimistic latch invites.

  it("releases so a failed response does not silence her forever", () => {
    const latch = createResponseLatch();
    latch.claim(0);
    latch.release(); // what the socket's `error` handler does
    expect(latch.active).toBe(false);
    expect(latch.claim(1)).toBe(true);
  });

  it("breaks a latch that was never closed at all", () => {
    // Neither `response.done` nor `error` is guaranteed to arrive — a dropped
    // frame or an abandoned response strands the latch. Without this she would
    // simply never speak again, which is exactly the failure the socket's own
    // comments record having shipped before.
    const latch = createResponseLatch();
    latch.claim(0);
    expect(latch.releaseIfStuck(RESPONSE_STUCK_AFTER_MS - 1)).toBe(false);
    expect(latch.active).toBe(true);
    expect(latch.releaseIfStuck(RESPONSE_STUCK_AFTER_MS)).toBe(true);
    expect(latch.active).toBe(false);
    expect(latch.claim(RESPONSE_STUCK_AFTER_MS + 1)).toBe(true);
  });

  it("reports breaking a stuck latch once, not on every tick", () => {
    // The caller logs on a true return. A latch that reported itself broken
    // every tick would bury the log the way it was broken to protect.
    const latch = createResponseLatch();
    latch.claim(0);
    expect(latch.releaseIfStuck(RESPONSE_STUCK_AFTER_MS)).toBe(true);
    expect(latch.releaseIfStuck(RESPONSE_STUCK_AFTER_MS + 1)).toBe(false);
  });

  it("never reports a healthy latch as stuck", () => {
    const latch = createResponseLatch();
    expect(latch.releaseIfStuck(10_000_000)).toBe(false);
    latch.claim(1_000);
    latch.release();
    expect(latch.releaseIfStuck(10_000_000)).toBe(false);
  });

  it("dates the watchdog from the response starting, not from the request", () => {
    // A slow round-trip must not eat the budget: a response confirmed late
    // still gets its full allowance before being called stuck.
    const latch = createResponseLatch();
    latch.claim(0);
    latch.confirm(5_000);
    expect(latch.releaseIfStuck(RESPONSE_STUCK_AFTER_MS)).toBe(false);
    expect(latch.releaseIfStuck(5_000 + RESPONSE_STUCK_AFTER_MS)).toBe(true);
  });
});
