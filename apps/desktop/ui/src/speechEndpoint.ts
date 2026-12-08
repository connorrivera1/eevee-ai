/**
 * Deciding when he has stopped talking, on this machine.
 *
 * # Why this has to exist for local transcription to be possible at all
 *
 * ElevenLabs Scribe was doing two jobs, not one. It turned audio into words,
 * and it decided where an utterance ended — `commit_strategy: "vad"`, server
 * side. Replacing only the first job leaves a local transcriber with no idea
 * when to run, which is why "just call whisper instead" is not a swap.
 *
 * This is the second job, done here, from the RMS the capture worklet already
 * computes for every chunk. Nothing new is measured and nothing leaves the
 * machine.
 *
 * # Why it is a ratio and never a level
 *
 * The single most important line in this file, and it comes from a fact about
 * the owner rather than about audio: **he is quieter than his television.** Any
 * absolute threshold that reliably ignores a TV also ignores him, and any
 * threshold quiet enough to hear him answers the TV. That is not a tuning
 * problem to be solved with a better constant; it is the wrong axis.
 *
 * So speech is defined relative to the room's own floor, which is measured
 * continuously and only while nobody is speaking. A loud room raises the bar, a
 * silent one lowers it, and a man who mumbles is still four times his own
 * ambient noise when he talks.
 *
 * This is the same principle `turnHeldSpeech` in `realtimeVoice.ts` already
 * uses — peak against ambient, never peak against a number — and it is
 * deliberately consistent with it rather than a second opinion about the same
 * microphone.
 *
 * # What happens when it is wrong
 *
 * It is allowed to be wrong, because the caller falls back. An utterance this
 * ends too early produces a short local transcript, and an utterance it never
 * ends hits `maxUtteranceMs` and is transcribed anyway. Neither can make her
 * deaf: the Scribe path stays live alongside it until the local transcript
 * actually arrives. That is the property that made it safe to build this
 * without the owner sitting at the microphone to tune it — the failure mode is
 * "the network path answered first", not silence.
 */

export interface EndpointSettings {
  /**
   * How far above the room's own floor counts as him.
   *
   * Four is deliberately generous. The cost of being too eager is a turn that
   * ends mid-sentence; the cost of being too shy is a turn that never ends and
   * falls back to Scribe — and of the two, only the first is something he
   * would notice as broken.
   */
  speechRatio: number;
  /**
   * Silence after speech that ends the utterance.
   *
   * 600ms matches the `vad_silence_threshold_secs: 0.6` the Scribe session was
   * configured with, so the felt rhythm of talking to her does not change when
   * the transcriber underneath does.
   */
  silenceMs: number;
  /**
   * Speech required before an ending is believed.
   *
   * A cough, a chair, a door — all of them clear a ratio test for one or two
   * chunks. Requiring a quarter second of it is what separates an utterance
   * from a noise, and it is the same 250ms floor whisper.cpp's own VAD uses.
   */
  minSpeechMs: number;
  /**
   * The longest one utterance may run before it is cut and transcribed anyway.
   *
   * A ceiling rather than a guess: if the ratio test is mis-tuned for his room
   * and never sees silence, this is what stops a turn from growing without
   * bound. Thirty seconds is far longer than anything he says in one breath.
   */
  maxUtteranceMs: number;
  /**
   * How long the room is measured before anything is called speech.
   *
   * # Why this is necessary rather than tidy
   *
   * Without it the endpointer cannot start. A ratio needs a floor, a floor has
   * to come from somewhere, and the only somewhere is the room — but until the
   * floor is known, an ordinary quiet room sits far above the arithmetic
   * minimum and therefore reads as speech, which means the floor never updates,
   * which means it reads as speech forever. The first version of this file had
   * exactly that bug and its own tests caught it: every chunk of a silent room
   * came back `speech`.
   *
   * Four hundred milliseconds, and during it the floor takes the MINIMUM
   * observed level rather than an average — so if he happens to be talking as
   * the microphone opens, his voice raises the maximum and leaves the floor
   * where it belongs.
   */
  calibrationMs: number;
}

export const DEFAULT_ENDPOINT_SETTINGS: EndpointSettings = {
  speechRatio: 4,
  silenceMs: 600,
  minSpeechMs: 250,
  maxUtteranceMs: 30_000,
  calibrationMs: 400,
};

/** What the endpointer believes right now. */
export type EndpointState =
  /** Nobody is talking. The floor is being measured. */
  | "quiet"
  /** He is talking. Audio for this utterance should be kept. */
  | "speech"
  /** He has stopped. The caller should transcribe what it buffered. */
  | "ended";

/**
 * The smallest ambient floor we will ever believe.
 *
 * A microphone in a genuinely silent room reports numbers near zero, and
 * dividing by one of those makes every chunk look like shouting. This is the
 * denominator's floor, not a speech threshold — it exists so the ratio stays
 * arithmetic rather than becoming an accident.
 */
const MINIMUM_FLOOR = 1e-4;

/**
 * How fast the floor follows the room.
 *
 * Slow on purpose. The floor must not chase his voice — that is what would let
 * a long sentence normalise itself into silence and end the turn mid-word — so
 * it only moves while nothing is being said, and even then gently.
 */
const FLOOR_RISE = 0.02;
const FLOOR_FALL = 0.2;

export class SpeechEndpointer {
  private floor = MINIMUM_FLOOR;
  private speechStartedAt: number | null = null;
  private lastSpeechAt: number | null = null;
  private settings: EndpointSettings;
  /** When the microphone opened, so calibration can end. */
  private openedAt: number | null = null;
  /** The quietest thing heard during calibration. */
  private calibrationFloor = Number.POSITIVE_INFINITY;

  constructor(settings: EndpointSettings = DEFAULT_ENDPOINT_SETTINGS) {
    this.settings = settings;
  }

  /** Forget the current utterance. Called when a turn is taken or abandoned. */
  reset(): void {
    this.speechStartedAt = null;
    this.lastSpeechAt = null;
  }

  /**
   * Forget the room as well, for a genuinely new session.
   *
   * Separate from [`reset`] because they answer different questions. Between
   * utterances the floor is the most valuable thing the endpointer knows and
   * throwing it away would re-calibrate on every turn; between *sessions* the
   * microphone may be a different device in a different room.
   */
  recalibrate(): void {
    this.reset();
    this.openedAt = null;
    this.calibrationFloor = Number.POSITIVE_INFINITY;
    this.floor = MINIMUM_FLOOR;
  }

  /** The room's measured noise floor, for logging a decision he can check. */
  get ambient(): number {
    return this.floor;
  }

  /** True once enough speech has been heard for an ending to mean anything. */
  get holdsSpeech(): boolean {
    return this.speechStartedAt !== null;
  }

  /** True while the room is still being measured and nothing counts as speech. */
  get calibrating(): boolean {
    return (
      this.openedAt === null
      || this.lastObservedAt - this.openedAt < this.settings.calibrationMs
    );
  }

  private lastObservedAt = 0;

  /**
   * Take one chunk's loudness and say where the utterance stands.
   *
   * `atMs` is passed rather than read from a clock so this is a pure function
   * of its inputs and can be tested against a scripted room without waiting in
   * real time for six hundred milliseconds of silence.
   */
  observe(rms: number, atMs: number): EndpointState {
    // A malformed measurement is not evidence of anything. Treating NaN as
    // silence would end a turn; treating it as speech would extend one. It is
    // neither, so the utterance simply does not advance.
    if (!Number.isFinite(rms) || rms < 0) {
      return this.speechStartedAt === null ? "quiet" : "speech";
    }
    this.lastObservedAt = atMs;
    this.openedAt ??= atMs;

    // Measuring the room. Nothing is speech yet, whatever its level — see
    // `calibrationMs`. The MINIMUM is kept rather than an average so that a
    // sentence spoken as the microphone opens raises the maximum and leaves
    // the floor where it belongs.
    if (atMs - this.openedAt < this.settings.calibrationMs) {
      this.calibrationFloor = Math.min(this.calibrationFloor, rms);
      this.floor = Math.max(this.calibrationFloor, MINIMUM_FLOOR);
      return "quiet";
    }

    const speaking = rms > Math.max(this.floor, MINIMUM_FLOOR) * this.settings.speechRatio;

    if (speaking) {
      if (this.speechStartedAt === null) this.speechStartedAt = atMs;
      this.lastSpeechAt = atMs;
      // The floor is NOT updated here. Letting his own voice raise it is
      // exactly how a long sentence would talk itself into silence.
      if (
        this.settings.maxUtteranceMs > 0
        && atMs - this.speechStartedAt >= this.settings.maxUtteranceMs
      ) {
        return this.finish();
      }
      return "speech";
    }

    // Quiet: this is the only moment the room gets to say how loud it is.
    // Rising slowly and falling faster, so a door slamming does not raise the
    // bar against him for the next minute.
    const target = Math.max(rms, MINIMUM_FLOOR);
    this.floor += (target - this.floor) * (target > this.floor ? FLOOR_RISE : FLOOR_FALL);

    if (this.speechStartedAt === null || this.lastSpeechAt === null) return "quiet";

    const spoken = this.lastSpeechAt - this.speechStartedAt;
    const silent = atMs - this.lastSpeechAt;
    if (silent < this.settings.silenceMs) return "speech";
    if (spoken < this.settings.minSpeechMs) {
      // Long enough silence, but there was never really an utterance — a cough
      // or a chair. Drop it without ever reporting an ending, so the caller
      // does not transcribe a noise and hand her a hallucinated sentence.
      this.reset();
      return "quiet";
    }
    return this.finish();
  }

  /**
   * Report an ending exactly once.
   *
   * Edge-triggered rather than a level the caller has to clear. The first
   * version returned `"ended"` for every silent chunk after the end, so a
   * caller that transcribed on each one would have sent the same utterance to
   * whisper twenty times and answered him twenty times. Making the state
   * machine safe is better than documenting a discipline the caller has to
   * remember.
   */
  private finish(): EndpointState {
    this.reset();
    return "ended";
  }
}
