/**
 * Keeping the last few seconds of microphone audio, so a finished turn can be
 * handed to the speaker verifier.
 *
 * # Why a ring and not a per-turn buffer
 *
 * The obvious design starts a buffer when a turn starts and closes it when the
 * turn ends. It does not work here, because the turn *start* arrives from the
 * server: `input_audio_buffer.speech_started` is emitted after the endpointer
 * has already heard him, which means the first syllables — the ones that carry
 * the most speaker identity — are already in the past by the time anyone knows a
 * turn exists.
 *
 * A ring that is always recording has no such edge. When the turn closes, the
 * tail of the ring already contains it, onset and all.
 *
 * # Bounded by construction
 *
 * The socket now stays open for hours so proactive speech has somewhere to go,
 * which makes "grows with the conversation" a real leak rather than a
 * theoretical one. The ring is a fixed allocation, written in a circle, and its
 * memory does not depend on how long he talks or how long the app runs.
 *
 * # Why the tail and not the whole turn
 *
 * Speaker identity is carried in a few seconds of voice. Beyond that the extra
 * audio costs latency and payload and adds nothing measurable, so a five-minute
 * monologue costs exactly what a five-second question does.
 */

/** How much audio the ring holds. Comfortably more than the tail ever taken. */
export const RING_SECONDS = 12;

/**
 * Longest slice handed to the verifier.
 *
 * Matches the sidecar's own cap, so the two cannot disagree about what was
 * measured. Eight seconds of 24 kHz mono is about 384 KB before base64 — a
 * payload that crosses the Tauri bridge in single-digit milliseconds.
 */
export const MAX_TURN_SECONDS = 8;

/**
 * Shortest slice worth sending.
 *
 * Below this there is not enough voice to identify anybody, and the sidecar says
 * so with a distinct status rather than a low score. Filtering here saves the
 * round trip; the sidecar keeps its own check because this one can be bypassed.
 */
export const MIN_TURN_SECONDS = 0.35;

/**
 * A fixed-size circle of microphone samples.
 *
 * Holds Int16 rather than Float32 — half the memory, and the exact format the
 * verifier wants, so no conversion happens on the path that matters.
 */
export class TurnAudioRing {
  private readonly samples: Int16Array;
  /** Where the next sample goes. */
  private cursor = 0;
  /** Total samples ever written, so a partially-filled ring reads correctly. */
  private written = 0;

  constructor(private readonly rate: number) {
    this.samples = new Int16Array(Math.max(1, Math.floor(rate * RING_SECONDS)));
  }

  /** Append one chunk of microphone audio. */
  write(chunk: Int16Array): void {
    for (const sample of chunk) {
      this.samples[this.cursor] = sample;
      this.cursor = (this.cursor + 1) % this.samples.length;
    }
    this.written += chunk.length;
  }

  /** How many samples have been written since a given mark. */
  since(mark: number): number {
    return Math.max(0, this.written - mark);
  }

  /** The current write position, for marking the start of a turn. */
  mark(): number {
    return this.written;
  }

  /**
   * The audio written since `mark`, capped to the most recent
   * [`MAX_TURN_SECONDS`], or `null` when there is too little to identify anyone.
   *
   * Returns the *tail* rather than the head when a turn overruns the cap: the
   * end of a long utterance is as good for identity as the start, and taking the
   * tail means a turn longer than the ring still yields real audio instead of
   * whatever happened to survive.
   */
  sliceSince(mark: number): Int16Array | null {
    const available = Math.min(this.since(mark), this.samples.length);
    const wanted = Math.min(available, Math.floor(this.rate * MAX_TURN_SECONDS));
    if (wanted < Math.floor(this.rate * MIN_TURN_SECONDS)) return null;

    const out = new Int16Array(wanted);
    // Walk backwards from the newest sample so the slice is the tail.
    let read = (this.cursor - wanted + this.samples.length * 2) % this.samples.length;
    for (let index = 0; index < wanted; index += 1) {
      out[index] = this.samples[read];
      read = (read + 1) % this.samples.length;
    }
    return out;
  }
}

/**
 * Base64 for the Tauri bridge.
 *
 * Chunked because `String.fromCharCode(...bytes)` on 384 KB overflows the
 * argument limit and throws — a failure that would appear only on long turns,
 * which is exactly where it would be hardest to attribute.
 */
export function encodePcm(samples: Int16Array): string {
  const bytes = new Uint8Array(samples.buffer, samples.byteOffset, samples.byteLength);
  let binary = "";
  const stride = 0x8000;
  for (let index = 0; index < bytes.length; index += stride) {
    binary += String.fromCharCode(...bytes.subarray(index, index + stride));
  }
  return btoa(binary);
}
