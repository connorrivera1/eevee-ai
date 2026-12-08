/**
 * Turning the realtime socket's text into Eevee's actual voice.
 *
 * # The shape, and why it is this shape
 *
 * The owner asked for four things that looked mutually exclusive: his own
 * ElevenLabs voice, the register the LoRA was trained on, a model that is
 * genuinely smart, and low latency. The reason they looked exclusive is that
 * speech-to-speech emits audio directly — there is no sentence anywhere for a
 * rewriter to touch, and the voice belongs to whoever generated it.
 *
 * Asking the realtime socket for **text** instead dissolves it. Everything that
 * made realtime worth having is a property of its *input* side — one socket,
 * always listening, a model deciding whether he actually spoke, interruption as
 * a first-class event — and none of that is lost by taking words back rather
 * than sound. What is gained is a sentence, in our hands, before anything is
 * spoken.
 *
 * ```
 *   mic ─► realtime ─► text ─► phrase ─► LoRA restyle ─► ElevenLabs ─► speaker
 *          0.49s               split      0.29s           ~0.15s
 * ```
 *
 * # Why it is split into phrases
 *
 * The same reason the old path was: she starts speaking once she has finished a
 * thought, not once she has finished the answer. Restyling and synthesis then
 * overlap with the rest of the reply still arriving, so only the opening phrase
 * costs anything the owner can feel.
 *
 * # What this module does not do
 *
 * Decide anything about truth. `validate_eevee_response` on the Rust side
 * applies the address policy, runs the LoRA, and refuses any restyle that
 * invented or dropped a figure — see `voice_guard`. This only moves text
 * through it in the right order.
 */

import { splitSpokenPhrases } from "./speechChunker";

export interface RealtimeSpeechOptions {
  /**
   * Restyle and validate one phrase, returning what should actually be said.
   *
   * The Rust `validate_eevee_response` command: address policy, then the
   * rewrite LoRA, then the figure guard, with the grounded text returned
   * unchanged whenever the restyle cannot be trusted.
   */
  refine(phrase: string, opening: boolean): Promise<string>;
  /** Hand a finished phrase to ElevenLabs. */
  speak(phrase: string): Promise<void> | void;
  /** Stop speaking at once — he has started talking. */
  stop(): void;
}

/**
 * Accumulates streamed text and speaks it phrase by phrase.
 *
 * Stateful on purpose: the delta stream arrives in fragments that mean nothing
 * on their own, and the decision "is there a complete thought here yet" needs
 * the buffer that has built up so far.
 */
export class RealtimeSpeechQueue {
  private pending = "";
  private queued = false;
  /** Serialises synthesis so phrases are spoken in the order they were written. */
  private chain: Promise<void> = Promise.resolve();
  /** Bumped on interruption so in-flight work for the old turn is discarded. */
  private generation = 0;

  constructor(private readonly options: RealtimeSpeechOptions) {}

  /** New characters from the socket. */
  push(delta: string): void {
    this.pending += delta;
    // Cut eagerly until the first phrase is out: that gap is the only one he
    // experiences as Eevee being slow, because after it she is already
    // talking over the rest of the work.
    const split = splitSpokenPhrases(this.pending, !this.queued);
    this.pending = split.rest;
    for (const phrase of split.phrases) this.enqueue(phrase);
  }

  /** The turn ended; speak whatever thought was left unfinished. */
  finish(): void {
    const tail = this.pending.trim();
    this.pending = "";
    if (tail) this.enqueue(tail);
  }

  /**
   * Resolves once everything queued *so far* has been restyled and spoken.
   *
   * The number of turns a phrase takes to reach the speaker depends on how many
   * phrases are ahead of it and how long each restyle runs, so there is no
   * duration a caller can wait that means "the queue is done" — only this. Tests
   * await it instead of a timeout; a shutdown path can await it to let the
   * current thought finish.
   *
   * Never rejects: a restyle that throws drops its phrase and the queue carries
   * on, which is the behaviour {@link enqueue} already guarantees.
   *
   * The handle is taken at call time. Anything pushed afterwards is not covered,
   * and — deliberately — a handle taken before {@link interrupt} still resolves
   * when the abandoned work finishes, which is the only way to observe that it
   * finished without speaking.
   */
  idle(): Promise<void> {
    return this.chain;
  }

  /**
   * He started talking. Drop everything.
   *
   * Both halves matter: the buffer is cleared so a half-written sentence is
   * never spoken later out of context, and the generation is bumped so phrases
   * already in flight are discarded when their turn to speak arrives.
   */
  interrupt(): void {
    this.generation += 1;
    this.pending = "";
    this.queued = false;
    this.chain = Promise.resolve();
    this.options.stop();
  }

  private enqueue(phrase: string): void {
    const opening = !this.queued;
    this.queued = true;
    const generation = this.generation;
    this.chain = this.chain
      .then(async () => {
        if (generation !== this.generation) return;
        const spoken = await this.options.refine(phrase, opening);
        // Checked again after the await: he may have interrupted while the
        // restyle was in flight, and speaking it now would be Eevee answering
        // a question he has already moved on from.
        if (generation !== this.generation || !spoken.trim()) return;
        await this.options.speak(spoken);
      })
      .catch(() => undefined);
  }
}
