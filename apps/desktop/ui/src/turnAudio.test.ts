import { describe, expect, it } from "vitest";
import {
  encodePcm,
  MAX_TURN_SECONDS,
  MIN_TURN_SECONDS,
  RING_SECONDS,
  TurnAudioRing,
} from "./turnAudio";

const RATE = 24_000;

function tone(samples: number, value = 1000): Int16Array {
  return Int16Array.from({ length: samples }, (_, index) => value + (index % 7));
}

describe("TurnAudioRing", () => {
  it("returns the audio spoken since a turn opened", () => {
    const ring = new TurnAudioRing(RATE);
    ring.write(tone(RATE)); // a second of earlier conversation
    const mark = ring.mark();
    ring.write(tone(RATE * 2)); // the turn itself
    const slice = ring.sliceSince(mark);
    expect(slice).not.toBeNull();
    expect(slice!.length).toBe(RATE * 2);
  });

  it("refuses a turn too short to identify anybody", () => {
    // "Too short to tell" and "not him" must never collapse into one answer —
    // one of them would have Eevee ignoring him for saying "yes".
    const ring = new TurnAudioRing(RATE);
    const mark = ring.mark();
    ring.write(tone(Math.floor(RATE * (MIN_TURN_SECONDS / 2))));
    expect(ring.sliceSince(mark)).toBeNull();
  });

  it("caps a long turn at the tail rather than growing without bound", () => {
    // A five-minute monologue must cost what a five-second question costs. The
    // socket now stays open for hours, so this is a real leak, not a theoretical
    // one.
    const ring = new TurnAudioRing(RATE);
    const mark = ring.mark();
    ring.write(tone(RATE * 60));
    const slice = ring.sliceSince(mark);
    expect(slice!.length).toBe(RATE * MAX_TURN_SECONDS);
  });

  it("keeps the END of an overrunning turn, not the beginning", () => {
    // The tail is as good for identity as the onset, and taking it means a turn
    // longer than the ring still yields real audio instead of whatever happened
    // to survive being overwritten.
    const ring = new TurnAudioRing(RATE);
    const mark = ring.mark();
    ring.write(tone(RATE * 2, 111));
    ring.write(tone(RATE * MAX_TURN_SECONDS, 222));
    const slice = ring.sliceSince(mark)!;
    expect(slice.length).toBe(RATE * MAX_TURN_SECONDS);
    expect(slice[0]).toBeGreaterThanOrEqual(222);
  });

  it("never allocates more than its fixed ring, however long the app runs", () => {
    const ring = new TurnAudioRing(RATE);
    for (let index = 0; index < 40; index += 1) ring.write(tone(RATE));
    const mark = ring.mark();
    ring.write(tone(RATE * 3));
    // Still correct after wrapping many times over.
    expect(ring.sliceSince(mark)!.length).toBe(RATE * 3);
    expect(RING_SECONDS).toBeGreaterThan(MAX_TURN_SECONDS);
  });

  it("reads correctly before the ring has filled once", () => {
    const ring = new TurnAudioRing(RATE);
    const mark = ring.mark();
    ring.write(tone(RATE));
    const slice = ring.sliceSince(mark)!;
    expect(slice.length).toBe(RATE);
    expect(slice.every((value) => value >= 1000)).toBe(true);
  });

  it("survives a mark taken longer ago than the ring can hold", () => {
    // The turn is older than the buffer. The honest answer is the newest audio
    // there is, not a crash and not silence.
    const ring = new TurnAudioRing(RATE);
    const mark = ring.mark();
    ring.write(tone(RATE * (RING_SECONDS + 10)));
    const slice = ring.sliceSince(mark)!;
    expect(slice.length).toBe(RATE * MAX_TURN_SECONDS);
  });
});

describe("encodePcm", () => {
  it("encodes a full-length turn without overflowing the argument limit", () => {
    // String.fromCharCode(...bytes) on 384 KB throws. That failure would appear
    // only on long turns, which is exactly where it would be hardest to trace.
    const samples = tone(RATE * MAX_TURN_SECONDS);
    const encoded = encodePcm(samples);
    expect(encoded.length).toBeGreaterThan(0);
    expect(atob(encoded).length).toBe(samples.byteLength);
  });

  it("round-trips the exact bytes, little-endian", () => {
    // The verifier reads these as '<i2'. A byte-order mistake here would not
    // error — it would produce a plausible embedding of noise.
    const samples = Int16Array.from([0, 1, -1, 32767, -32768, 1234]);
    const decoded = atob(encodePcm(samples));
    const bytes = Uint8Array.from(decoded, (character) => character.charCodeAt(0));
    expect(new Int16Array(bytes.buffer)).toEqual(samples);
  });
});
