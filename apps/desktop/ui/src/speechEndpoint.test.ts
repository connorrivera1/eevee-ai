import { describe, expect, it } from "vitest";
import {
  DEFAULT_ENDPOINT_SETTINGS,
  SpeechEndpointer,
  type EndpointState,
} from "./speechEndpoint";

/** Feed a scripted room to the endpointer and collect what it concluded. */
function play(
  endpointer: SpeechEndpointer,
  chunks: Array<{ rms: number; ms: number }>,
): EndpointState[] {
  return chunks.map((chunk) => endpointer.observe(chunk.rms, chunk.ms));
}

/** A run of identical chunks, 20ms apart, the cadence the worklet posts at. */
function level(rms: number, count: number, from: number): Array<{ rms: number; ms: number }> {
  return Array.from({ length: count }, (_unused, index) => ({
    rms,
    ms: from + index * 20,
  }));
}

describe("SpeechEndpointer", () => {
  it("ends a turn after he stops, and not before", () => {
    const endpointer = new SpeechEndpointer();
    // A quiet room, then a second of speech, then silence.
    const script = [
      ...level(0.001, 25, 0), //      500ms of room
      ...level(0.05, 50, 500), //   1000ms of him
      ...level(0.001, 50, 1500), // 1000ms of room again
    ];
    const states = play(endpointer, script);

    expect(states.slice(0, 25).every((state) => state === "quiet")).toBe(true);
    // Still mid-utterance while he is talking.
    expect(states.slice(25, 75).every((state) => state === "speech")).toBe(true);
    // And exactly one ending, not one per silent chunk after it.
    expect(states.filter((state) => state === "ended")).toHaveLength(1);

    // The ending lands after the configured silence, not immediately.
    const endedAt = states.indexOf("ended");
    const silenceHeld = (endedAt - 75) * 20;
    expect(silenceHeld).toBeGreaterThanOrEqual(DEFAULT_ENDPOINT_SETTINGS.silenceMs - 20);
    expect(silenceHeld).toBeLessThanOrEqual(DEFAULT_ENDPOINT_SETTINGS.silenceMs + 40);
  });

  /**
   * The test this whole file exists for.
   *
   * He is quieter than his television. An absolute threshold that ignores the
   * TV also ignores him — so the only way both can be true is if "speech" means
   * "loud relative to THIS room", and the room is allowed to be loud.
   */
  it("hears a quiet man in a loud room", () => {
    const loud = new SpeechEndpointer();
    // A television at a level far above his speaking voice, for long enough
    // that the floor has settled on it.
    play(loud, level(0.02, 300, 0));
    const ambientWithTv = loud.ambient;
    expect(ambientWithTv).toBeGreaterThan(0.01);

    // Now he talks over it — louder than the TV, but nowhere near a level a
    // fixed threshold tuned for a silent room would have used.
    const states = play(loud, level(0.1, 30, 6_000));
    expect(states.every((state) => state === "speech")).toBe(true);

    // And in a silent room the same voice is heard just as well, which is the
    // half that a ratio makes free.
    const quiet = new SpeechEndpointer();
    play(quiet, level(0.0005, 100, 0));
    expect(play(quiet, level(0.01, 10, 2_000)).every((s) => s === "speech")).toBe(true);
  });

  it("never lets his own voice raise the floor against him", () => {
    // The failure this guards: if the floor followed speech, a long sentence
    // would normalise itself, the ratio would collapse, and the turn would end
    // in the middle of a word.
    const endpointer = new SpeechEndpointer();
    play(endpointer, level(0.001, 50, 0));
    const before = endpointer.ambient;
    const states = play(endpointer, level(0.08, 500, 1_000)); // ten seconds
    expect(endpointer.ambient).toBeCloseTo(before, 5);
    expect(states.every((state) => state === "speech")).toBe(true);
  });

  it("drops a cough instead of transcribing it", () => {
    const endpointer = new SpeechEndpointer();
    play(endpointer, level(0.001, 50, 0));
    // Two chunks of noise — 40ms, well under the 250ms an utterance needs.
    play(endpointer, level(0.05, 2, 1_000));
    const after = play(endpointer, level(0.001, 60, 1_040));
    expect(after).not.toContain("ended");
    // And it left no half-utterance behind for the next real one to inherit.
    expect(endpointer.holdsSpeech).toBe(false);
  });

  it("cuts an utterance that never ends rather than growing forever", () => {
    // If the ratio is mis-tuned for his room and silence is never observed,
    // this is the only thing that stops a turn buffering without bound.
    const endpointer = new SpeechEndpointer({
      ...DEFAULT_ENDPOINT_SETTINGS,
      maxUtteranceMs: 1_000,
    });
    play(endpointer, level(0.001, 20, 0));
    const states = play(endpointer, level(0.09, 100, 500));
    expect(states).toContain("ended");
  });

  it("treats a malformed measurement as neither speech nor silence", () => {
    const endpointer = new SpeechEndpointer();
    play(endpointer, level(0.001, 50, 0));
    expect(endpointer.observe(Number.NaN, 1_000)).toBe("quiet");
    play(endpointer, level(0.05, 20, 1_020));
    // Mid-utterance, a NaN must not be read as the silence that ends it.
    expect(endpointer.observe(Number.NaN, 1_500)).toBe("speech");
    expect(endpointer.observe(-1, 1_520)).toBe("speech");
  });

  it("reports one ending per utterance, and starts clean on the next", () => {
    const endpointer = new SpeechEndpointer();
    play(endpointer, level(0.001, 30, 0));

    const first = play(endpointer, [
      ...level(0.05, 30, 600),
      ...level(0.001, 45, 1_200),
    ]);
    expect(first.filter((state) => state === "ended")).toHaveLength(1);

    // The caller resets when it takes the audio; the next utterance must be
    // judged on its own rather than inheriting the last one's timestamps.
    endpointer.reset();
    const second = play(endpointer, [
      ...level(0.05, 30, 3_000),
      ...level(0.001, 45, 3_600),
    ]);
    expect(second.filter((state) => state === "ended")).toHaveLength(1);
  });

  it("settles its floor to a room that gets quieter faster than one that gets louder", () => {
    // Asymmetric on purpose: a door slamming must not raise the bar against him
    // for the next minute, but a room that genuinely goes quiet should let him
    // be heard at once.
    const rising = new SpeechEndpointer();
    play(rising, level(0.0005, 50, 0));
    play(rising, level(0.01, 20, 1_000));
    const afterRise = rising.ambient;

    const falling = new SpeechEndpointer();
    play(falling, level(0.01, 100, 0));
    play(falling, level(0.0005, 20, 2_000));
    const afterFall = falling.ambient;

    // Rise covers a small fraction of the gap in 20 chunks; fall covers nearly
    // all of it in the same number.
    expect(afterRise).toBeLessThan(0.005);
    expect(afterFall).toBeLessThan(0.002);
  });
});

/**
 * A real utterance, measured.
 *
 * The endpointer's own tests drive it with scripted levels, which proves the
 * arithmetic and proves nothing about speech. This is the RMS of an actual
 * spoken sentence — "Eevee, pull up the build log and tell me what failed" —
 * at exactly the chunk size and sample rate the capture worklet produces
 * (800 samples, 16kHz, 50ms), with a second of real room noise either side.
 *
 * Generated once from `say`/`afconvert` output rather than recomputed in the
 * test, so the suite needs no audio tooling and cannot drift with the voice
 * synthesiser's own version.
 */
const SPOKEN_UTTERANCE_RMS: readonly number[] = [
  0.000354, 0.00036, 0.000356, 0.000345, 0.000364, 0.000349, 0.000357, 0.000339,
  0.000356, 0.000342, 0.000352, 0.000374, 0.000343, 0.000356, 0.000343, 0.000361,
  0.00034, 0.000346, 0.000347, 0.000362, 0.221125, 0.274038, 0.152655, 0.156113,
  0.166843, 0.113054, 0.043124, 0.001194, 7.3e-05, 7.1e-05, 7.7e-05, 0.011201,
  0.167656, 0.22054, 0.201759, 0.203764, 0.208882, 0.124246, 0.005506, 0.061311,
  0.192174, 0.060234, 0.148939, 0.223633, 0.201109, 0.112463, 0.155705, 0.208045,
  0.209484, 0.179838, 0.068459, 0.189769, 0.210974, 0.183886, 0.040509, 0.150667,
  0.220121, 0.206369, 0.225923, 0.276258, 0.252239, 0.220821, 0.201564, 0.212105,
  0.110828, 0.009666, 0.004934, 0.121367, 0.211664, 0.186233, 0.160083, 0.138383,
  0.099, 0.064, 0.002242, 0.000185, 9.8e-05, 7.1e-05, 5.2e-05, 0.000328,
  0.000359, 0.000363, 0.000344, 0.000352, 0.000351, 0.000363, 0.000339, 0.000355,
  0.000345, 0.000345, 0.00038, 0.000342, 0.000354, 0.000345, 0.000359, 0.000341,
  0.000347, 0.000339, 0.000357,
];

/** 50ms per chunk, the cadence the worklet posts at. */
const CHUNK_MS = 50;

/**
 * The endpointer against speech, rather than against arithmetic.
 *
 * Everything above drives it with levels chosen to exercise a branch, which
 * proves the logic and proves nothing about a voice. This runs the measured RMS
 * of a real spoken sentence through it, at the exact chunk size and rate the
 * capture worklet produces — including the mid-sentence pauses that are the
 * whole reason endpointing is hard.
 */
describe("SpeechEndpointer on a real utterance", () => {
  it("finds exactly one utterance and ends it after he finishes", () => {
    const endpointer = new SpeechEndpointer();
    const states = SPOKEN_UTTERANCE_RMS.map((rms, index) =>
      endpointer.observe(rms, index * CHUNK_MS),
    );

    // One sentence, one ending. A pause between clauses must not split it into
    // two requests — the failure `SCRIBE_VAD_SILENCE_SECS` documents as the
    // reason its own silence window cannot be lowered.
    expect(states.filter((state) => state === "ended")).toHaveLength(1);

    // The ending lands after the speech, not during it. The last loud chunk is
    // the last of his sentence; everything after it is room.
    const lastLoud = SPOKEN_UTTERANCE_RMS.reduce(
      (latest, rms, index) => (rms > 0.02 ? index : latest),
      -1,
    );
    const endedAt = states.indexOf("ended");
    expect(endedAt).toBeGreaterThan(lastLoud);
    // And promptly — within a couple of chunks of the configured silence.
    expect((endedAt - lastLoud) * CHUNK_MS).toBeLessThanOrEqual(
      DEFAULT_ENDPOINT_SETTINGS.silenceMs + 3 * CHUNK_MS,
    );

    // The room before he spoke was never mistaken for speech.
    expect(states.slice(0, 15).every((state) => state === "quiet")).toBe(true);
  });

  it("holds through the pauses inside the sentence", () => {
    // This utterance contains two near-silent chunks mid-sentence (the gap
    // after "Eevee,"). An endpointer that ends on the first quiet chunk would
    // cut his request in half and answer the fragment.
    const endpointer = new SpeechEndpointer();
    const states = SPOKEN_UTTERANCE_RMS.map((rms, index) =>
      endpointer.observe(rms, index * CHUNK_MS),
    );
    const firstSpeech = states.indexOf("speech");
    const endedAt = states.indexOf("ended");
    const middle = states.slice(firstSpeech, endedAt);
    expect(middle).not.toContain("ended");
    expect(middle.filter((state) => state === "speech").length).toBeGreaterThan(20);
  });
});
