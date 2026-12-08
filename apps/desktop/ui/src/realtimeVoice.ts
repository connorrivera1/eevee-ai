/**
 * One socket, open in both directions, always listening.
 *
 * # Why this replaces the cascade
 *
 * The old conversational path was Scribe transcribing, an endpointer waiting
 * out 400ms of silence, the Claude gateway thinking against a ~22,000-token
 * fixed prompt, and ElevenLabs synthesising — four network hops in series, each
 * one waiting on the last. A day of tuning took real time out of it and never
 * fixed the thing the owner actually meant:
 *
 * > "It can't cut me off if it's not listening to me actively, don't you get
 * > that?"
 *
 * He was right, and it is a property of the shape rather than the speed. A
 * cascade *cannot* listen while it talks: the microphone is closed during
 * synthesis, and interruption has to be simulated by ducking the audio and
 * waiting for a transcript to come back over the network to confirm it. That is
 * a machine pretending to be interrupted after the fact.
 *
 * A speech-to-speech model holds one socket carrying audio both ways. It hears
 * him over its own voice, and stops because it heard him — not because
 * something downstream noticed and asked it to. Measured on his machine: 0.88s
 * to first audio, against several seconds for the cascade.
 *
 * # What still lives elsewhere
 *
 * Claude is not gone. It keeps the work it is good at — durable goals, agentic
 * multi-step tasks — and is reached from here as a tool. What moved is the
 * conversation, which is the part that had to be instant.
 *
 * # Trust
 *
 * The socket is opened with an ephemeral token minted in Rust
 * (`realtime_voice.rs`); the owner's API key never enters the webview. Model
 * output is speech and tool calls, never instructions to this module.
 */

import { encodePcm, TurnAudioRing } from "./turnAudio";
import { createResponseLatch } from "./responseLatch";

/** Sample rate the realtime API speaks, both directions. */
export const REALTIME_SAMPLE_RATE = 24_000;

/**
 * Microphone chunk size, in milliseconds.
 *
 * Smaller than the 50ms the old path settled on, because here the audio *is*
 * the conversation rather than the input to a transcriber: the model's own
 * endpointer sees exactly what arrives, so a coarse chunk delays it noticing he
 * has started talking, which is the moment interruption depends on.
 */
export const MIC_CHUNK_MS = 20;

/**
 * Whether a turn's audio actually contained someone talking.
 *
 * # Why a loudness check exists in a design that rejected loudness checks
 *
 * The turn *detector* is semantic on purpose — an energy threshold cannot tell
 * the owner from a cough, which is the failure that moved this whole path off
 * `server_vad`. This is the opposite direction and does not reintroduce that
 * problem: it never *starts* a turn, it only refuses to believe a transcript
 * whose audio was silent. Energy is bad evidence that someone spoke and
 * excellent evidence that nobody did.
 *
 * It is here because a phrase list cannot do this job. Whisper-family decoders
 * hallucinate fluent, real sentences on silence, in any language they know, and
 * no enumeration of them will ever be complete — the ones on the owner's screen
 * were Mandarin, Korean and Russian. What every one of them has in common is
 * not their wording. It is that the microphone was quiet.
 *
 * # Why this is measured against his room and not against a constant
 *
 * The first version of this was a single hardcoded floor of 0.01, chosen from a
 * general idea of what speech "usually" measures. It made Eevee completely
 * deaf, and his log says exactly why — every turn in a whole session, including
 * the ones where he was talking:
 *
 *     peak 0.0002 · 0.0008 · 0.0084 · 0.0098 · 0.0020 · 0.0090 · 0.0082
 *
 * His microphone's loudest moment was 0.0098 against a floor of 0.01. The
 * absolute number is a property of his gain staging, his room and his distance
 * from the mic, and guessing it is not something this code gets to do. What is
 * stable across all hardware is the *contrast*: speech runs an order of
 * magnitude above the room it is spoken in, and on his own numbers that ratio
 * is roughly 20:1 (0.0005 idle, 0.0098 loud).
 *
 * So the room measures itself, continuously, and a turn has to stand out from
 * it. Three ways to pass, deliberately generous, because every one of these
 * thresholds fails toward answering him:
 *
 *   - loud on any hardware        -> believed outright
 *   - well above his own ambient  -> believed
 *   - too quiet to be any voice   -> refused
 */
export const SPEECH_CONFIDENT_RMS = 0.02;
export const SPEECH_ABSOLUTE_MIN_RMS = 0.0025;
export const SPEECH_AMBIENT_RATIO = 3;

/**
 * How many finished-but-untranscribed turns to keep measurements for.
 *
 * A ceiling rather than a tuned value: transcripts normally arrive within a
 * second, so anything beyond a handful means the drain has failed, and the
 * oldest measurement is by then far too stale to judge a turn by.
 */
export const MAX_BANKED_TURNS = 8;

/** One finished turn, waiting for its transcript. */
interface BankedTurn {
  /** Loudest RMS during the turn. */
  peak: number;
  /** The turn's audio, base64 PCM, or null when it was too short to matter. */
  audio: string | null;
}

/** What to do with a turn once its transcript has come back. */
export interface TranscriptDecision {
  /** Ask the model to reply. */
  answer: boolean;
  /** Record these as the owner's words. False for anything refused. */
  attribute: boolean;
  /** Remove this item from the session, or null when there is nothing to remove. */
  deleteItemId: string | null;
}

/**
 * Decide a committed turn's fate.
 *
 * Extracted because refusing a turn has three separate consequences that were
 * previously one `if`, and two of them were missing:
 *
 *   1. Do not answer it. This part worked.
 *   2. Do not *attribute* it to him. `onOwnerText` fed the HUD and the durable
 *      record before the gate ran, so every refused turn — every hallucinated
 *      Mandarin sentence, every TikTok — was still written down as something
 *      the owner said.
 *   3. Do not leave it in the session. An ignored turn is still a user message
 *      in the model's history, so the television's line waits there and gets
 *      answered on his next real turn. The gate looked like it was leaking when
 *      it was actually working and then being undermined a turn later.
 */
export async function decideTranscript(
  heard: string,
  audio: TurnAudio,
  itemId: string,
  shouldAnswer: (transcript: string, audio: TurnAudio) => boolean | Promise<boolean>,
): Promise<TranscriptDecision> {
  if (await shouldAnswer(heard, audio)) {
    return { answer: true, attribute: true, deleteItemId: null };
  }
  return { answer: false, attribute: false, deleteItemId: itemId || null };
}

/** What the microphone measured across one committed turn. */
export interface TurnAudio {
  /** Loudest RMS during the turn. */
  peak: number;
  /** The room's own level, tracked continuously between turns. */
  ambient: number;
  /**
   * The turn's own audio, base64 PCM, for speaker verification.
   *
   * Carried on the same object as the meter because they describe the same
   * turn and are needed by the same decision. It was previously handed to
   * `onTurnAudio` instead — *after* the turn had already been accepted, fire
   * and forget — which is why a working verifier could never refuse anything.
   *
   * Absent when the turn was too short to have banked any.
   */
  pcm?: string;
  /** The rate `pcm` was captured at. Never assumed downstream. */
  rate?: number;
}

/**
 * The rule, extracted so it can be tested against his real numbers rather than
 * against numbers invented to make it pass.
 */
export function turnHeldSpeech({ peak, ambient }: TurnAudio): boolean {
  // Unambiguous on any gain staging. Skips the ratio test so that a genuinely
  // noisy room — where ambient itself is high — cannot lock him out.
  if (peak >= SPEECH_CONFIDENT_RMS) return true;
  // Below this nothing is a human voice, and this is the guard that stops a
  // silent room from certifying its own noise: with ambient near zero, any
  // faint tick clears a mere ratio.
  if (peak < SPEECH_ABSOLUTE_MIN_RMS) return false;
  return peak >= ambient * SPEECH_AMBIENT_RATIO;
}

/**
 * How willing the turn detector is to decide he has finished speaking.
 *
 * `low` after the owner's report of the default energy VAD: "it keeps
 * perceiving me as talking to it so it just keeps answering random shit I'm not
 * saying."
 *
 * `server_vad` is an energy threshold — any sound above it starts a turn, so a
 * cough, a passing conversation, or a keyboard is indistinguishable from him.
 * `semantic_vad` runs a model over the audio and asks whether an utterance was
 * actually addressed to Eevee and actually finished. `low` eagerness makes it
 * wait longer and require more before answering, which is the correct trade
 * here: a slightly slower reply is a far smaller cost than a confident answer
 * to something he never said.
 */
export const TURN_DETECTION_EAGERNESS = "low";

export interface RealtimeCredential {
  value: string;
  /** Unix SECONDS, from the mint response. */
  expires_at: number;
  model: string;
}

/**
 * Whether a minted credential is still worth opening a socket with.
 *
 * The Rust side documented `expires_at` as the thing "the webview reconnects
 * rather than letting a session die mid-sentence" on, and no code on this side
 * ever read the field — there is no reconnect path at all; every teardown goes
 * to "off" and waits for a fresh summon.
 *
 * A reconnect mid-session is still not implemented, and this is not it. What it
 * does is refuse to open a socket with a token that is already dead, which
 * turns an opaque handshake failure — "she just does not answer" — into a
 * stated reason. `expires_at` is in seconds; `now` is in milliseconds, and
 * getting that wrong in either direction is a bug that only shows up minutes
 * later.
 */
export function credentialIsUsable(
  credential: Pick<RealtimeCredential, "expires_at">,
  nowMs: number,
): boolean {
  if (!Number.isFinite(credential.expires_at) || credential.expires_at <= 0) {
    // A mint that returned no expiry at all is not evidence of expiry. Opening
    // the socket and letting the handshake speak is better than refusing on a
    // missing field.
    return true;
  }
  return credential.expires_at * 1_000 > nowMs;
}

export interface RealtimeTool {
  name: string;
  description: string;
  parameters: unknown;
}

export interface RealtimeHandlers {
  /**
   * Hand over any audio captured before this session opened, exactly once.
   *
   * A getter rather than a value because the session is created before the
   * wake that will supply it in some paths, and "take" because delivering the
   * same pre-roll into a second session would replay a request he already
   * made.
   */
  /**
   * The audio from just before the wake, with the rate the helper produced it
   * at. The rate is not decoration — see the check at the append site.
   */
  takePreroll?: () => { pcm: string; rate: number } | null;
  /** Somewhere to say what was dropped and why. Optional. */
  onDiagnostic?: (message: string) => void;
  /** Eevee's words so far, cumulative. */
  onAssistantText(text: string): void;
  /**
   * Just the new characters.
   *
   * Separate from the cumulative text because the speech path is incremental:
   * it accumulates its own buffer, cuts finished phrases off the front and
   * speaks them while the rest is still arriving. Handing it the whole reply
   * each time would make it re-speak everything.
   */
  onAssistantDelta?(delta: string): void;
  /**
   * One line per turn saying where the wait actually went.
   *
   * Optional, and deliberately a callback rather than a direct log call: this
   * module has no business knowing where logs go, and the caller already owns
   * the bridge that writes them.
   *
   * It exists because the number the owner feels — the silence between him
   * finishing a sentence and Eevee starting one — was, on this path, entirely
   * unmeasured. His log shows first audio at 1.9s and 3.5s with no breakdown at
   * all, so there was no way to tell whether that was the transcriber, the
   * model, or the speech vendor. Three plausible suspects and no evidence.
   */
  onTurnTiming?(line: string): void;
  /** The owner's words, as the model hears them. */
  onOwnerText(text: string): void;
  /**
   * Whether a transcript is worth answering.
   *
   * The turn detector commits on sound; this decides whether the sound was
   * speech addressed to her. Returning false leaves the socket listening and
   * says nothing, which is what should happen when a door closes.
   */
  shouldAnswer(transcript: string, audio?: TurnAudio): boolean | Promise<boolean>;
  /** He started talking. Playback must stop *now*, not after a round trip. */
  onOwnerStartedSpeaking(): void;
  /** A turn finished. */
  onTurnComplete(assistantText: string): void;
  /** The model wants a tool run; resolve with the result as JSON text. */
  onToolCall(name: string, args: unknown): Promise<string>;
  onError(message: string): void;
  onClose(): void;
  /** 0..1, for the HUD ring. */
  onLevel?(level: number): void;
}

/** The worklet that ships microphone audio, unchanged by any transcriber. */
const MIC_WORKLET = `
const CHUNK_MS = ${MIC_CHUNK_MS};
const TARGET = ${REALTIME_SAMPLE_RATE};
class EeveeRealtimeMic extends AudioWorkletProcessor {
  constructor() {
    super();
    this.pending = [];
    this.chunk = Math.max(1, Math.round(sampleRate * CHUNK_MS / 1000));
  }
  process(inputs) {
    const channel = inputs[0] && inputs[0][0];
    if (!channel) return true;
    for (let i = 0; i < channel.length; i += 1) this.pending.push(channel[i]);
    while (this.pending.length >= this.chunk) {
      const block = this.pending.splice(0, this.chunk);
      const count = Math.max(1, Math.round(block.length * TARGET / sampleRate));
      const pcm = new Int16Array(count);
      const scale = count > 1 ? (block.length - 1) / (count - 1) : 0;
      let power = 0;
      for (let i = 0; i < count; i += 1) {
        const at = i * scale;
        const lo = Math.floor(at);
        const hi = Math.min(block.length - 1, lo + 1);
        const s = block[lo] + (block[hi] - block[lo]) * (at - lo);
        const c = Math.max(-1, Math.min(1, s));
        power += c * c;
        pcm[i] = c < 0 ? c * 32768 : c * 32767;
      }
      this.port.postMessage({ pcm: pcm.buffer, rms: Math.sqrt(power / count) }, [pcm.buffer]);
    }
    return true;
  }
}
registerProcessor("eevee-realtime-mic", EeveeRealtimeMic);
`;

function toBase64(bytes: Uint8Array): string {
  let binary = "";
  for (let index = 0; index < bytes.length; index += 1) {
    binary += String.fromCharCode(bytes[index]);
  }
  return window.btoa(binary);
}


/**
 * The session configuration.
 *
 * Split out and exported so the interruption settings can be asserted in a test
 * rather than trusted: `interrupt_response` is the single option this entire
 * change exists to turn on, and a later edit that drops it would restore
 * exactly the behaviour the owner has been complaining about all day, silently.
 */
/** When each stage of one turn happened, in wall-clock milliseconds. */
export interface TurnClock {
  /** He stopped talking. The zero point — see below. */
  stoppedAt: number;
  transcribedAt?: number;
  requestedAt?: number;
  reported: boolean;
}

/**
 * One line naming where the wait went.
 *
 * # Why this is measured from when HE stopped talking
 *
 * Every later mark would flatter the number. The silence he complains about
 * starts the moment he finishes a sentence, and the transcriber has already
 * spent time by the time a transcript exists — so reporting from transcription
 * onwards would produce a figure smaller than the one he is describing, which is
 * the most useless kind of measurement: precise and about the wrong thing.
 *
 * # Why a missing stage is a dash rather than a zero
 *
 * A stage that never happened and a stage that took no time are different
 * facts, and only one of them means something is wrong. Printing "0ms" for a
 * request that was never sent would hide exactly the failure worth finding.
 */
export function turnTimingLine(clock: TurnClock, firstTokenAt: number): string {
  const since = (at?: number) => (at === undefined ? "-" : `${at - clock.stoppedAt}ms`);
  const span = (from?: number, to?: number) =>
    from === undefined || to === undefined ? "-" : `${to - from}ms`;
  return (
    `realtime turn timing: heardAt=${since(clock.transcribedAt)}`
    + ` (transcribe=${span(clock.stoppedAt, clock.transcribedAt)})`
    + ` requested=${since(clock.requestedAt)}`
    + ` firstToken=${since(firstTokenAt)}`
    + ` (model=${span(clock.requestedAt, firstTokenAt)})`
  );
}

export function sessionConfiguration(
  instructions: string,
  tools: readonly RealtimeTool[],
): Record<string, unknown> {
  return {
    type: "session.update",
    session: {
      type: "realtime",
      instructions,
      // TEXT, not audio.
      //
      // This is the whole shape of the design. Taking text back rather than
      // speech keeps every property that made realtime worth moving to — one
      // socket, always listening, the model's own turn detection, interruption
      // as a first-class event — while leaving a *sentence* in our hands before
      // anything is spoken.
      //
      // That sentence is what the rewrite LoRA restyles and what
      // `voice_guard` checks for invented figures, and it is what ElevenLabs
      // then says in the owner's own voice. Audio output would have made all
      // three impossible: there is nothing to rewrite, nothing to check, and
      // the voice would be OpenAI's.
      output_modalities: ["text"],
      audio: {
        input: {
          format: { type: "audio/pcm", rate: REALTIME_SAMPLE_RATE },
          // Needed explicitly in text mode: without it the socket returns
          // answers with no record of what he said, and the conversation log
          // fills with replies to nothing.
          // Pinned to English on purpose. Left to auto-detect, a Whisper-family
          // transcriber handed near-silence does not return nothing — it
          // returns whatever its decoder finds most probable, and with no
          // language pinned that is frequently another language entirely. From
          // the owner's own screen, while he was not speaking at all:
          //
          //     > 我幫你。      ("I'll help you")
          //     > нечто.        ("something")
          //
          // and Eevee answered both. He speaks English; saying so removes the
          // decoder's freedom to wander into a language he never used.
          transcription: { model: "gpt-4o-mini-transcribe", language: "en" },
          // A model deciding whether he addressed her, not an energy gate.
          // See TURN_DETECTION_EAGERNESS.
          turn_detection: {
            type: "semantic_vad",
            eagerness: TURN_DETECTION_EAGERNESS,
            // Eevee does not get to decide when she answers. We do.
            //
            // With this true, the model replies the instant its endpointer
            // decides a turn ended — including when the audio contained no
            // words at all. The owner's log caught it exactly:
            //
            //     realtime conversation started
            //     realtime heard:
            //
            // An empty transcript, and a reply to it. That is the whole of
            // "she keeps answering stuff she's not hearing": a cough, a door,
            // a passing conversation commits a turn, transcribes to nothing,
            // and she answers the nothing.
            //
            // So the response is created below, by us, only once a transcript
            // has come back with actual words in it. Silence now produces
            // silence, which is the correct behaviour and was never available
            // while the model held this switch.
            create_response: false,
            interrupt_response: true,
          },
        },
      },
      tools: tools.map((tool) => ({
        type: "function",
        name: tool.name,
        description: tool.description,
        parameters: tool.parameters,
      })),
    },
  };
}

export interface RealtimeSession {
  /** Stop everything and release the microphone. */
  close(): void;
  /** Send a typed message, for the text box. */
  /** False when a response is still open, so the caller can hold the line. */
  sendText(text: string): boolean;
  /**
   * Push audio captured before this session existed into its input buffer.
   *
   * The wake word fires on the sound of her name, and this socket is only
   * opened afterwards — a handshake, `getUserMedia` and an audio worklet later.
   * The beginning of the request is spoken into a microphone that is not yet
   * open, and the result is not silence but a confident answer to a truncated
   * question. The detector kept those samples; this is where they go.
   *
   * Must be called before live capture starts, or the request arrives out of
   * order.
   */
  sendPrerollAudio(base64Pcm: string): void;
  /**
   * Replace the session's instructions with a freshly rendered set.
   *
   * # Why this has to exist
   *
   * Instructions were fetched exactly once, when the socket opened, and never
   * again — so on this path Eevee knew nothing that had happened since. Her own
   * instructions end with the sentence "Current runtime facts are supplied
   * separately with each owner turn", and on the realtime path nothing supplied
   * them; the context sync that keeps that promise lives only in the older
   * cascade. She has been answering from a snapshot of the moment she connected.
   *
   * That is most of why she reads as stupid on voice. It is not the model.
   */
  updateInstructions(instructions: string): void;
  readonly open: boolean;
}

/**
 * Open a realtime conversation.
 *
 * Resolves once the socket is configured and the microphone is live, so a
 * caller can show "listening" and mean it.
 */
export async function openRealtimeSession(
  credential: RealtimeCredential,
  instructions: string,
  tools: readonly RealtimeTool[],
  handlers: RealtimeHandlers,
): Promise<RealtimeSession> {
  if (!credentialIsUsable(credential, Date.now())) {
    throw new Error(
      "the realtime token expired before the socket was opened — say her name again",
    );
  }
  const socket = new WebSocket(
    `wss://api.openai.com/v1/realtime?model=${encodeURIComponent(credential.model)}`,
    // The ephemeral token rides the subprotocol because browsers cannot set
    // headers on a WebSocket. It expires in minutes and opens nothing else.
    ["realtime", `openai-insecure-api-key.${credential.value}`],
  );

  let closed = false;
  let stream: MediaStream | undefined;
  let context: AudioContext | undefined;
  let node: AudioWorkletNode | undefined;
  let workletUrl: string | undefined;
  let assistantText = "";
  /** Loudest microphone RMS in the turn currently being spoken. */
  let peakRms = 0;
  /** The room's own level, tracked continuously. See turnHeldSpeech. */
  let ambientRms = 0.001;
  /**
   * Finished turns waiting for their transcripts, oldest first.
   *
   * A single shared peak was wrong: transcription is asynchronous, so when he
   * speaks twice in quick succession the *second* turn's `speech_started` lands
   * before the *first* turn's transcript comes back, and the reset zeroes the
   * measurement that transcript was about to be judged on. The turn he actually
   * spoke then looks silent and is discarded. Closing each turn at
   * `speech_stopped` and matching transcripts to it in order removes the race
   * rather than narrowing it.
   */
  const closedTurns: BankedTurn[] = [];
  /**
   * Always recording, so a turn's onset is already captured by the time the
   * server says a turn began. See `turnAudio.ts` — `speech_started` arrives
   * after the endpointer has heard him, so the first syllables, which carry the
   * most speaker identity, are already in the past.
   */
  const ring = new TurnAudioRing(REALTIME_SAMPLE_RATE);
  /**
   * When each stage of the current turn happened.
   *
   * `stoppedAt` is the zero point on purpose: the wait he actually experiences
   * starts when HE stops talking, not when the transcript arrives or when the
   * request is sent. Measuring from any later mark would report a smaller number
   * than the one he is complaining about.
   *
   * Reset per turn. A turn that never gets answered simply never reports.
   */
  let turnClock: TurnClock | null = null;
  /**
   * Whether the server currently has a response in flight.
   *
   * A function call arrives *inside* a response: the server sends
   * `response.function_call_arguments.done` and only later `response.done` for
   * the response that asked for it. A fast tool therefore returns while that
   * response is still active, and the realtime API rejects a `response.create`
   * in that state — so the answer was never requested, and the turn ended in
   * silence with the rejection going to an `onError` nobody was watching.
   *
   * The owner saw her say "I'll grab a quick snapshot of the latest headlines",
   * the ledger recorded the lookup succeeding three seconds later, and she
   * never spoke again. That is the failure the latch's watchdog exists for.
   */
  /**
   * One open response at a time. See `responseLatch.ts` — it is a separate,
   * directly tested unit because raising it optimistically is what fixes her
   * talking over herself, and a latch that sticks is what would make her mute.
   */
  const responseLatch = createResponseLatch();
  let responseWatchdog: ReturnType<typeof setInterval> | undefined;

  /**
   * Claim the latch and ask for the response. Returns false when one is
   * already open and nothing was sent.
   *
   * The return value is the whole point. The first version of this called
   * `claim()` and then sent regardless — which is a latch that reports a
   * conflict to nobody, so the two callers that did not pre-check kept firing
   * a second `response.create` into a live response exactly as before. One
   * central guard here is worth more than three scattered ones, because the
   * path that mattered most is the one that never had a check: the response
   * that answers HIM, which an opening beat is most likely to collide with.
   */
  const openResponse = (): boolean => {
    if (!responseLatch.claim(Date.now())) return false;
    if (responseWatchdog === undefined) {
      // One timer for the socket's life, not one per response: it only has to
      // notice a latch nobody lowered, and it must not be possible to lose it
      // on a path that forgot to clear a per-response timeout.
      responseWatchdog = setInterval(() => {
        if (!responseLatch.releaseIfStuck(Date.now())) return;
        handlers.onError(
          "A realtime response never finished; releasing the speech latch so she can talk again.",
        );
      }, 5_000);
    }
    send({ type: "response.create" });
    return true;
  };

  /** An answer that has to wait for the active response to finish. */
  let answerPending = false;

  /** Where in the ring the turn being spoken started. */
  let turnMark = 0;

  const teardown = () => {
    closed = true;
    // A socket closing mid-response ends that response as surely as
    // `response.done` does, and leaves the watchdog with nothing to guard.
    responseLatch.release();
    if (responseWatchdog !== undefined) {
      clearInterval(responseWatchdog);
      responseWatchdog = undefined;
    }
    stream?.getTracks().forEach((track) => track.stop());
    node?.disconnect();
    if (workletUrl) URL.revokeObjectURL(workletUrl);
    void context?.close().catch(() => undefined);
    if (socket.readyState === WebSocket.OPEN || socket.readyState === WebSocket.CONNECTING) {
      socket.close();
    }
  };

  const send = (payload: unknown) => {
    if (closed || socket.readyState !== WebSocket.OPEN) return;
    socket.send(JSON.stringify(payload));
  };

  await new Promise<void>((resolve, reject) => {
    const failed = (message: string) => {
      teardown();
      // The handlers' own timers die with the attempt. `teardown` sets
      // `closed`, and the socket's close listener checks `closed` first — so
      // on every failure path the one call that cancels the idle and ceiling
      // timers was silently skipped. Each failed open then leaked a 240s
      // ceiling timer, and a retry storm turned that into bursts of hundreds
      // of "ceiling reached" lines firing four minutes after the storm —
      // found by Eevee herself, reading her own log: "noise hiding signal."
      handlers.onClose();
      reject(new Error(message));
    };
    socket.addEventListener("error", () => failed("Eevee could not reach the realtime voice service."));
    socket.addEventListener("open", () => {
      send(sessionConfiguration(instructions, tools));

      // The audio from before this socket existed, first — before a single
      // live frame.
      //
      // Ordering is the whole point and it is why this is drained here rather
      // than by the caller after `start()` resolves. By then the worklet is
      // already appending, and a pre-roll arriving second would hand the
      // transcriber "...what's the weather" followed by "hey Eevee what's th",
      // which is worse than losing the beginning outright.
      const preroll = handlers.takePreroll?.();
      if (preroll) {
        // The rate is CHECKED, not assumed.
        //
        // The session declares its input as PCM at `REALTIME_SAMPLE_RATE`, and
        // this appends the helper's bytes straight into that buffer. The helper
        // reports the rate it produced — `preroll_rate` travels all the way
        // from Swift through the Rust event into this object — and nothing
        // looked at it. If the two ever disagree, the transcriber is handed
        // audio at the wrong speed and returns confident nonsense for the one
        // moment that matters most: the words he said before she was listening.
        //
        // Dropping is right when they disagree. Losing the run-on beginning is
        // recoverable; a garbled transcript of it is answered.
        if (preroll.rate !== REALTIME_SAMPLE_RATE) {
          handlers.onDiagnostic?.(
            `pre-roll dropped: ${preroll.rate} Hz into a ${REALTIME_SAMPLE_RATE} Hz buffer`,
          );
        } else {
          send({ type: "input_audio_buffer.append", audio: preroll.pcm });
        }
      }

      void (async () => {
        try {
          stream = await navigator.mediaDevices.getUserMedia({
            audio: {
              echoCancellation: true,
              noiseSuppression: true,
              autoGainControl: true,
              channelCount: 1,
            },
            video: false,
          });
          if (closed) {
            // The session can be torn down while the permission prompt or the
            // browser's device hand-off is still pending. `teardown` could not
            // stop a stream that did not exist yet, so the late result must be
            // closed here or the input device stays live with no session using
            // it (including a Continuity Camera microphone on the owner's
            // phone).
            stream.getTracks().forEach((track) => track.stop());
            stream = undefined;
            return;
          }
          context = new AudioContext();
          workletUrl = URL.createObjectURL(new Blob([MIC_WORKLET], { type: "text/javascript" }));
          await context.audioWorklet.addModule(workletUrl);
          if (closed) return;
          node = new AudioWorkletNode(context, "eevee-realtime-mic");
          node.port.addEventListener(
            "message",
            (event: MessageEvent<{ pcm: ArrayBuffer; rms: number }>) => {
              const { pcm, rms } = event.data;
              // A view, not a copy: the buffer was transferred to us and is
              // read straight into the ring's own storage.
              ring.write(new Int16Array(pcm));
              // The loudest thing the microphone heard during this turn.
              if (rms > peakRms) peakRms = rms;
              // The room, measuring itself. Asymmetric on purpose: it falls
              // toward quiet quickly and rises very slowly, so this converges
              // on the noise floor rather than on whatever is happening now.
              // A symmetric average would be dragged up by his own voice and
              // then reject the next thing he said for not being loud enough.
              ambientRms += (rms - ambientRms) * (rms < ambientRms ? 0.05 : 0.0008);
              handlers.onLevel?.(Math.min(1, rms * 4));
              send({
                type: "input_audio_buffer.append",
                audio: toBase64(new Uint8Array(pcm)),
              });
            },
          );
          node.port.start();
          const source = context.createMediaStreamSource(stream);
          const silent = context.createGain();
          silent.gain.value = 0;
          source.connect(node);
          node.connect(silent);
          silent.connect(context.destination);
          if (context.state === "suspended") await context.resume();
          resolve();
        } catch {
          failed("Eevee could not open the microphone for realtime conversation.");
        }
      })();
    });
  });

  socket.addEventListener("close", () => {
    if (closed) return;
    teardown();
    handlers.onClose();
  });

  socket.addEventListener("message", (event) => {
    let message: Record<string, unknown>;
    try {
      message = JSON.parse(String(event.data));
    } catch {
      return;
    }
    const type = String(message.type ?? "");

    // He started talking. Stop playing over him at once — the model is already
    // abandoning its own turn, and waiting for it to tell us so would put the
    // round trip back in the one place it must never be.
    if (type === "input_audio_buffer.speech_started") {
      // Start measuring this turn's loudness from here, so a previous turn's
      // shout cannot vouch for this turn's silence.
      peakRms = 0;
      turnMark = ring.mark();
      handlers.onOwnerStartedSpeaking();
      return;
    }
    // The turn is over and its audio is final. Bank the measurement now rather
    // than at transcription time — the transcript arrives later, and by then
    // the next turn may already be overwriting the meter.
    if (type === "input_audio_buffer.speech_stopped") {
      // The zero point: he has stopped talking and the wait he feels begins.
      turnClock = { stoppedAt: Date.now(), reported: false };
      const spoken = ring.sliceSince(turnMark);
      closedTurns.push({ peak: peakRms, audio: spoken ? encodePcm(spoken) : null });
      // Bounded, because the drain below is not guaranteed. An unbounded queue
      // of numbers is a slow leak on a socket that stays open for hours.
      if (closedTurns.length > MAX_BANKED_TURNS) closedTurns.shift();
      peakRms = 0;
      return;
    }
    // A committed turn whose transcript never arrives.
    //
    // The FIFO assumed one shift per push, and only a *completed* transcription
    // shifts. This event is routine — the transcriber emits it for audio it
    // rejects, which is exactly the silent and hallucinated turns this gate
    // exists to catch — so without draining here, one occurrence offsets every
    // later turn by one for the life of the socket.
    //
    // Both directions of that are bad, and the second is worse than the first:
    // a real sentence gets judged against a previous silence and refused, and a
    // hallucination gets judged against a previous shout and answered.
    if (type === "conversation.item.input_audio_transcription.failed") {
      closedTurns.shift();
      return;
    }
    // Text, streamed. The caller cuts it into phrases, restyles each one and
    // hands it to ElevenLabs — the same speech path Eevee has always used.
    if (type === "response.output_text.delta" || type === "response.text.delta") {
      // First token of the answer. Reported here rather than at completion,
      // because the gap he experiences ends when she starts, not when she stops.
      if (turnClock && !turnClock.reported) {
        turnClock.reported = true;
        handlers.onTurnTiming?.(turnTimingLine(turnClock, Date.now()));
      }
      const delta = String(message.delta ?? "");
      assistantText += delta;
      handlers.onAssistantText(assistantText);
      handlers.onAssistantDelta?.(delta);
      return;
    }
    if (type === "conversation.item.input_audio_transcription.completed") {
      const heard = String(message.transcript ?? "").trim();
      // Transcripts come back in the order their turns closed, so the oldest
      // banked measurement is this one's. The fallback covers a commit that
      // never produced a `speech_stopped` — measure what is on the meter rather
      // than refusing him over a missing event.
      //
      // Shifted HERE, synchronously, before the await below. The queue's whole
      // job is to keep transcripts matched to the turns they came from, and a
      // shift that happened after an await could be overtaken by the next
      // transcript and hand this turn somebody else's audio.
      const banked = closedTurns.shift();
      const peak = banked?.peak ?? peakRms;
      // The clock is stamped before the gate rather than after it, because the
      // gate is now a round trip and timing it as though it were free would
      // hide exactly the latency this change introduces.
      const clock = turnClock;
      if (clock) clock.transcribedAt = Date.now();
      void decideTranscript(
        heard,
        {
          peak,
          ambient: ambientRms,
          pcm: banked?.audio ?? undefined,
          rate: banked?.audio ? REALTIME_SAMPLE_RATE : undefined,
        },
        String(message.item_id ?? ""),
        (transcript, audio) => handlers.shouldAnswer(transcript, audio),
      ).then((decision) => {
        if (closed) return;
        if (decision.attribute) handlers.onOwnerText(heard);
        if (decision.answer) {
          // This is the response an unprompted line is most likely to collide
          // with: an opening beat is streaming and a transcript lands in the
          // middle of it. It had no guard at all — not even the old one — and
          // it is what actually fired the rejected request in his log.
          //
          // Dropped rather than queued when the latch is held. A transcript is
          // a moment, not a message: answering it thirty seconds late, after
          // whatever she was saying finishes, is worse than not answering it.
          // `answerPending` is not an option either — it is a single boolean
          // shared with the tool path, with one drain.
          if (!openResponse()) {
            handlers.onError(
              "Heard him while she was still speaking; leaving that turn rather than talking over her own sentence.",
            );
          } else if (clock) {
            clock.requestedAt = Date.now();
          }
        }
        if (decision.deleteItemId !== null) {
          send({ type: "conversation.item.delete", item_id: decision.deleteItemId });
        }
      });
      return;
    }
    if (type === "response.function_call_arguments.done") {
      const name = String(message.name ?? "");
      const callId = String(message.call_id ?? "");
      let args: unknown = {};
      try {
        args = JSON.parse(String(message.arguments ?? "{}"));
      } catch {
        args = {};
      }
      void handlers
        .onToolCall(name, args)
        .catch((error) => JSON.stringify({ status: "failed", error: String(error) }))
        .then((output) => {
          // Submitting the output is always legal, whatever is in flight.
          send({
            type: "conversation.item.create",
            item: { type: "function_call_output", call_id: callId, output },
          });
          // The model does not resume on its own after a tool result — but a
          // second `response.create` while one is active is rejected outright,
          // so it waits for `response.done` when it has to.
          // The model does not resume on its own after a tool result, so if
          // the latch refuses, the ask is remembered and made at response.done.
          if (!openResponse()) answerPending = true;
        });
      return;
    }
    if (type === "response.created") {
      // Latch only — never `openResponse` here. This is the echo of a
      // response.create, so sending another would answer the echo with a new
      // request and loop forever.
      //
      // `openResponse` already raised the latch, because the window between
      // asking and this echo is exactly where the second response used to slip
      // through. This still matters twice over: a response the SERVER opens on
      // its own is latched too, and re-arming the watchdog here dates it from
      // the response actually starting rather than from when we asked.
      responseLatch.confirm(Date.now());
      return;
    }
    if (type === "response.done") {
      responseLatch.release();
      const finished = assistantText.trim();
      assistantText = "";
      if (finished) handlers.onTurnComplete(finished);
      // The tool result landed mid-response; now there is room to ask for the
      // answer it was fetched for.
      if (answerPending) {
        answerPending = false;
        openResponse();
      }
      return;
    }
    if (type === "error") {
      const error = message.error as { message?: string } | undefined;
      // An error ends whatever was in flight — with exactly one exception, and
      // it is the error this whole change is about. "Conversation already has
      // an active response in progress" means the OTHER response is still
      // live; releasing on it hands the next queued line a clear latch and it
      // collides for real. Releasing here was the second half of the cascade
      // his log shows.
      //
      // Every other error still releases, because a failed response that never
      // lowers the latch is how she stops speaking altogether. And even this
      // one is not held forever: if the API ever sends it with no live
      // response, the watchdog breaks the latch within 60 seconds and says so.
      if (!/active response in progress/i.test(error?.message ?? "")) {
        responseLatch.release();
      }
      handlers.onError(error?.message ?? "The realtime voice service reported an error.");
    }
  });

  return {
    close: teardown,
    sendPrerollAudio(base64Pcm: string) {
      if (!base64Pcm) return;
      // Straight into the input buffer, unmodified: the sidecar already
      // resampled it to this socket's rate, so exactly one place knows the
      // wire format and nothing here can disagree with it.
      send({ type: "input_audio_buffer.append", audio: base64Pcm });
    },
    sendText(text: string): boolean {
      const trimmed = text.trim();
      // Nothing to say is not a failure to say it.
      if (!trimmed) return true;
      // Refused while a response is still open.
      //
      // The latch is already held for the tool-call path, which waits
      // for `response.done` before it answers. Nothing else did: an unprompted
      // line released by the speech drain went straight to
      // `conversation.item.create` + `response.create`, and a second
      // `response.create` against a live response is the socket error
      // "conversation already has an active response".
      //
      // The drain's own guard is `phase === "speaking"`, which is not the same
      // condition — between a tool call returning and her next words, a
      // response is open and the phase is not "speaking". So the hold I added
      // upstream narrows the window and this closes it.
      //
      // Returning false rather than throwing, because the drain already knows
      // what to do with a refusal: put the line back and try on the next drain.
      if (responseLatch.active) return false;
      send({
        type: "conversation.item.create",
        item: { type: "message", role: "user", content: [{ type: "input_text", text: trimmed }] },
      });
      // Re-checked by `openResponse` itself; if it refuses between the two
      // calls the item is already on the conversation and will be answered
      // with the next response rather than lost.
      return openResponse();
    },
    updateInstructions(instructions: string) {
      const trimmed = instructions.trim();
      if (!trimmed) return;
      // Instructions only. Sending the whole session object again would reset
      // turn detection and transcription to whatever this call happened to
      // include, and a refresh that silently re-enables `create_response` would
      // bring back the answering-at-nothing bug the owner reported three times.
      //
      // `type` is required on EVERY session.update, not only the first. Without
      // it the API rejects the whole message:
      //
      //     realtime error: Missing required parameter: 'session.type'.
      //
      // Seventeen times in one of his sessions. And the failure is silent in the
      // way that matters — the socket stays up and the conversation carries on,
      // so the only visible symptom is that her instructions quietly stop being
      // refreshed: she keeps answering from whatever context she had when the
      // socket opened, and gradually stops knowing what time it is or what he
      // is working on. Exactly the drift `runtime_facts` exists to prevent.
      send({
        type: "session.update",
        session: { type: "realtime", instructions: trimmed },
      });
    },
    get open() {
      return !closed && socket.readyState === WebSocket.OPEN;
    },
  };
}
