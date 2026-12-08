/**
 * Running Eevee's conversation on the realtime socket.
 *
 * # What this replaces and why
 *
 * The old conversational path was four network services in series — transcribe,
 * endpoint, think, synthesise — and the owner spent a day telling me it was
 * slow before saying the thing that actually diagnosed it:
 *
 * > "It can't cut me off if it's not listening to me actively, don't you get
 * > that?"
 *
 * That is not a latency complaint. A cascade closes the microphone while it
 * speaks; interruption has to be *simulated* afterwards, by ducking the audio
 * and waiting for a transcript to confirm what happened. However fast each
 * stage becomes, it is still a machine taking turns.
 *
 * This holds one socket carrying audio both ways, so she hears him over her own
 * voice and stops because she heard him.
 *
 * # Falling back rather than failing
 *
 * If the socket will not open — no key, no network, the model unavailable — the
 * caller keeps the old path. That is a worse Eevee, and it is an enormous
 * amount better than a silent one, so the failure is reported and life goes on.
 */

import { useCallback, useEffect, useRef, useState } from "react";
import type { RealtimeHandlers } from "./realtimeVoice";
import { RealtimeSpeechQueue } from "./realtimeSpeech";
import { hasSubstantiveWords } from "./hermesVoice";
import { observeAmbientAudioTurn } from "./ambientAudioTurn";
import { explicitlyInvokesEevee, hasStrongSelfDirectedMarkers } from "./localTranscription";
import {
  openRealtimeSession,
  turnHeldSpeech,
  type RealtimeCredential,
  type RealtimeSession,
  type RealtimeTool,
} from "./realtimeVoice";

/**
 * How long a rendered set of runtime facts stays good enough.
 *
 * Twenty seconds because that is well inside the resolution of anything the
 * facts describe — how long he has been in an editor, what is on screen, what
 * broke — and comfortably longer than a burst of short turns.
 */
export const FACTS_REFRESH_MIN_MS = 20_000;

/**
 * How long the microphone stays open after he stops talking to her.
 *
 * # Why this exists
 *
 * > "Keeps picking up on things I'm not saying and answering random B.S."
 *
 * The old cascade disarmed itself — "Follow-up window elapsed and microphone
 * disarmed" — because, in its own words, a mic that never disarms is a mic the
 * owner did not consent to. The realtime path was built without that, so once
 * summoned it listened until the app closed. An afternoon of television got an
 * unlimited run at her, and every gate downstream had to be perfect forever.
 *
 * Ninety seconds: longer than any pause in a real exchange — he thinks, he
 * types, he looks something up — and short enough that a room he has walked out
 * of goes quiet on its own rather than holding a conversation with the news.
 *
 * Re-summoning is one keystroke, and the timer resets the instant he speaks, so
 * a genuine conversation never hits it.
 */
/**
 * Longest a turn's audio may take before the next line is released anyway.
 *
 * `RealtimeSpeechQueue.idle()` resolves when every phrase queued so far has
 * been restyled and spoken, and it never rejects — but it can only resolve if
 * the chain keeps moving. A restyle that hangs, or an ElevenLabs stream that
 * stalls without erroring, would otherwise leave the speech queue holding its
 * line forever and Eevee silent for the rest of the session.
 *
 * Two minutes: longer than the overnight rundown, which is the longest thing
 * she says, and short enough that a genuine stall is a pause rather than the
 * end of her voice.
 */
export const AUDIO_SETTLE_CEILING_MS = 120_000;

/**
 * Resolve when she has actually stopped speaking — or when waiting stops being
 * reasonable.
 *
 * Deliberately not `Promise.race` on a bare timer: the timer has to be cleared
 * when the audio wins, or every turn leaves a two-minute handle alive and a
 * long session accumulates hundreds of them.
 */
export function audioSettled(
  speech: Pick<RealtimeSpeechQueue, "idle">,
  ceilingMs: number = AUDIO_SETTLE_CEILING_MS,
): Promise<void> {
  return new Promise((resolve) => {
    let settled = false;
    const done = () => {
      if (settled) return;
      settled = true;
      clearTimeout(timer);
      resolve();
    };
    // Bare `setTimeout`, not `window.setTimeout`: this module is exercised
    // under vitest's default node environment, where `window` is undefined and
    // the throw would take the whole continuation with it — the exchange would
    // never fire and she would go silent after her first sentence.
    const timer = setTimeout(done, ceilingMs);
    void speech.idle().then(done, done);
  });
}

export const FOLLOW_UP_WINDOW_MS = 90_000;

/**
 * The longest the microphone may stay open without a turn Eevee answered.
 *
 * A hard ceiling, not a second follow-up window: nothing the room can produce
 * resets it. Four minutes because the 90-second window already closes an
 * ordinary lull, so this only ever runs out when *something else* has been
 * holding the session open — and four minutes of a Zoom call in earshot is
 * already more than he agreed to.
 */
export const UNANSWERED_CEILING_MS = 240_000;

/**
 * How long the speaker check may take before the turn stays context-only.
 *
 * # Why there is a deadline at all
 *
 * This call is now in front of every answer, which means every way it can be
 * slow is a way Eevee can be slow. The embedder runs in a sidecar process: it
 * can be starting up, paging in a model, or wedged. None of those conditions
 * proves Connor spoke, so none may open the response path.
 *
 * Eight hundred milliseconds because the measured embed is tens of ms and the
 * transcript he is waiting on already cost most of a second — so this is a
 * bound on pathology, not a budget the normal path spends. A turn that trips it
 * remains context-only and the log identifies the unavailable gate.
 */
export const VOICE_JUDGEMENT_TIMEOUT_MS = 800;

/** What the Rust gate concluded. Mirrors `TurnJudgement` in `lib.rs`. */
export interface TurnJudgement {
  answer: boolean;
  reason: string;
  status: string;
  score?: number | null;
  note?: string | null;
  source?: "live_room" | "phone_call" | "television" | "video_playback"
    | "music" | "system_audio" | "unknown";
  source_confidence?: number;
  source_calibration_receipt_sha256?: string | null;
  source_note?: string | null;
}

export interface RealtimeEmergencyVoiceTurnReceipt {
  state: string;
  confirmation_request?: {
    challenge_id: string;
    prompt: string;
    channel: string;
    issued_at_ms: number;
    expires_at_ms: number;
  } | null;
  confirmation_result?: string | null;
  action_ready: boolean;
  external_action_performed: boolean;
  calibration_loaded: boolean;
  observed_signal_count: number;
}

/**
 * Ask Rust whether that was him, talking to her.
 *
 * Never rejects and never hangs. Every failure — no audio banked, a dead
 * sidecar, a slow one — resolves to silence. Inability to prove Connor spoke is
 * not permission to answer an ambient turn.
 */
export async function judgeTurn(
  invoke: <T>(command: string, args?: Record<string, unknown>) => Promise<T>,
  turn: { pcm?: string; rate?: number; anchored?: boolean },
  timeoutMs: number = VOICE_JUDGEMENT_TIMEOUT_MS,
): Promise<TurnJudgement> {
  const remainSilent = (reason: string): TurnJudgement => ({
    answer: false,
    reason,
    status: "unavailable",
    score: null,
    note: null,
  });
  if (!turn.pcm || !turn.rate) return remainSilent("verification-unavailable");

  let timer: ReturnType<typeof setTimeout> | undefined;
  const deadline = new Promise<TurnJudgement>((resolve) => {
    timer = setTimeout(() => resolve(remainSilent("verifier-slow")), timeoutMs);
  });
  try {
    return await Promise.race([
      invoke<TurnJudgement>("judge_turn", {
        pcmBase64: turn.pcm,
        rate: turn.rate,
        anchored: turn.anchored ?? true,
      }).catch(() => remainSilent("verifier-failed")),
      deadline,
    ]);
  } finally {
    // Cleared on every path. Without this a long session accumulates one live
    // handle per turn, which is the leak the audio-settle helper was written to
    // avoid and would be reintroduced here.
    if (timer !== undefined) clearTimeout(timer);
  }
}

export type RealtimePhase = "off" | "connecting" | "listening" | "speaking" | "failed";

export interface RealtimeVoiceOptions {
  /** Tauri invoke, so this is testable without the desktop shell. */
  invoke: <T>(command: string, args?: Record<string, unknown>) => Promise<T>;
  /** Eevee's words, streamed. */
  onAssistantText?: (text: string) => void;
  /** The owner's words, as the model heard them. */
  onOwnerText?: (text: string) => void;
  /** A finished exchange, for the durable record. */
  onExchange?: (ownerText: string, assistantText: string) => void;
  onLevel?: (level: number) => void;
  /** Backend-issued emergency challenge; never generated or paraphrased here. */
  onEmergencyPrompt?: (prompt: string, channel: string) => void;
  /** State telemetry only. This is never evidence that an external action ran. */
  onEmergencyState?: (receipt: RealtimeEmergencyVoiceTurnReceipt) => void;
  /** Reported once, so the caller can fall back to the old path. */
  onUnavailable?: (reason: string) => void;
  /**
   * The microphone closed without anyone asking it to.
   *
   * Fires when the follow-up window lapses or the socket drops. Without it the
   * caller's own idea of whether Eevee is listening survives the microphone
   * being released: the HUD went on saying she could hear him for as long as
   * the app stayed open, and Escape — the one key he has for shutting her up —
   * read that stale flag and opened the microphone instead of closing it.
   */
  onDisarmed?: (reason: "idle" | "closed") => void;
  /** See `RealtimeHandlers.takePreroll`. */
  takePreroll?: () => { pcm: string; rate: number } | null;
  /**
   * He cut her off. Everything queued behind her sentence is now stale.
   *
   * See `RealtimeWiring.onOwnerInterrupted` — the queue's own `clear` was
   * written and tested for exactly this and never wired to anything.
   */
  onOwnerInterrupted?: () => void;
  /**
   * Speak one already-restyled phrase in the owner's ElevenLabs voice.
   *
   * Supplied by the caller because the synthesiser and its audio graph belong
   * to the app, not to this hook. Absent means text only — useful in tests and
   * harmless in practice.
   */
  speak?: (phrase: string) => Promise<void> | void;
  /** Stop the synthesiser at once. */
  stopSpeaking?: () => void;
}

/** What the handlers need, separated from React so they can be tested plainly. */
export interface RealtimeWiring {
  /** Passed straight through — see `RealtimeHandlers.takePreroll`. */
  takePreroll?: () => { pcm: string; rate: number } | null;
  /** Cuts the streamed text into phrases and speaks them. */
  speech: RealtimeSpeechQueue;
  invoke: <T>(command: string, args?: Record<string, unknown>) => Promise<T>;
  setPhase: (phase: RealtimePhase) => void;
  setError: (message: string) => void;
  onClosed: () => void;
  /** Reads and writes the last thing he said, so a turn can be recorded as a pair. */
  ownerText: { current: string };
  options: RealtimeVoiceOptions;
  /**
   * Push freshly rendered runtime facts into the live session.
   *
   * Called the instant he starts speaking rather than when his transcript
   * arrives, and the gap is the entire trick: transcription takes most of a
   * second, so the facts land while he is still talking and are in front of the
   * model before it composes a word. Refreshing at transcript time would race
   * the answer it is supposed to inform.
   */
  refreshFacts?: () => void;
  /**
   * He started talking over her. Drop the proactive backlog.
   *
   * Not an optimisation — a correctness fix. Interrupting abandons her turn
   * immediately, but the continuation that runs when a turn ends still calls
   * `finished()` and drains, so the NEXT queued line went out into the
   * sentence he had just interrupted her to say. `SpeechQueue.clear` existed
   * and was tested for this and had no caller at all.
   */
  onOwnerInterrupted?: () => void;
  /**
   * Close the microphone: he has not said anything for a while.
   *
   * Armed when a turn finishes and cancelled the moment he speaks again, so it
   * only ever fires on a room he is no longer talking in.
   */
  onIdle?: () => void;
}

/**
 * Everything the socket calls back into, as one plain object.
 *
 * Extracted from the hook so the behaviour that matters — recording an
 * exchange, running a tool, yielding the moment he speaks — can be tested
 * without mounting React. The hook below is then only state plumbing.
 */
export function buildRealtimeHandlers(wiring: RealtimeWiring): RealtimeHandlers {
  const { invoke, setPhase, setError, onClosed, ownerText, options, speech, takePreroll } =
    wiring;
  // Held here rather than in React state: the socket's callbacks outlive any
  // render, and a timer that a re-render forgot about is a mic that never shuts.
  /**
   * When the tool she is waiting on started, or null when she is not working.
   *
   * # Why the timers need this
   *
   * Both disarm timers measure *wall-clock silence*, and a tool call is
   * silence. The owner asked for the news: she said she would fetch it, the
   * lookup took a few seconds, and the ninety-second window — armed when her
   * acknowledgement finished — closed the session underneath her. The ledger
   * shows the lookup succeeding at 1785512851, on a session that had already
   * disarmed at 1785512624. The answer had nowhere to go.
   *
   * So the timers I added this morning to stop her talking over herself gave
   * her a new way to stop talking altogether. Silence while she is working is
   * not the silence they were built to catch.
   */
  let workingSince: number | null = null;
  // Exact backend challenge bound to the next confirmation. It is never
  // inferred from transcript content and is cleared on terminal outcomes.
  let emergencyChallengeId: string | null = null;


  /**
   * The longest a tool may hold the microphone open.
   *
   * A bound rather than a licence: without it a hung tool pins the microphone
   * open forever, which is exactly the property the ceiling exists to prevent.
   *
   * It has to be *longer* than the follow-up window or it does nothing at all —
   * the first version was sixty seconds against a ninety-second window, so the
   * patience had already lapsed by the time the timer thought to check it and
   * the deferral never fired once. Caught by the test below rather than in
   * production, which is the entire point of having built the harness.
   */
  const TOOL_PATIENCE_MS = FOLLOW_UP_WINDOW_MS + 45_000;

  /** Is she genuinely mid-tool, rather than stuck on one? */
  const working = () =>
    workingSince !== null && Date.now() - workingSince < TOOL_PATIENCE_MS;

  let idleTimer: ReturnType<typeof setTimeout> | undefined;
  const cancelIdle = () => {
    if (idleTimer !== undefined) clearTimeout(idleTimer);
    idleTimer = undefined;
  };
  const armIdle = () => {
    cancelIdle();
    if (!wiring.onIdle) return;
    idleTimer = setTimeout(() => {
      if (working()) {
        // Not idle — working. Wait again rather than hanging up on her.
        armIdle();
        return;
      }
      void invoke("js_log", {
        message: `realtime follow-up window elapsed after ${FOLLOW_UP_WINDOW_MS}ms; microphone disarmed`,
      }).catch(() => undefined);
      wiring.onIdle?.();
    }, FOLLOW_UP_WINDOW_MS);
  };

  // The ceiling the follow-up window cannot provide.
  //
  // `armIdle` is cancelled by `onOwnerStartedSpeaking`, and the turn detector
  // fires that on *sound*, not on speech. So a room with a television in it
  // resets the 90-second window every few seconds and the microphone never
  // closes. This is not hypothetical — the owner's own `ui.log` has a session
  // opened at 1785440127 with turn hits at 440133, 440187, 440346, 440411,
  // 440445, 440536 and 440544, every one of them wordless, and no disarm line
  // anywhere after it. Roughly seven minutes of open microphone bought by
  // nothing but noise, with far-field noise reduction on.
  //
  // So there are two clocks. The short one measures "he has stopped talking"
  // and any sound may reset it. This one measures "nobody has actually said
  // anything to her", and *only a turn she answered* resets it — which is the
  // one thing ambient noise, by construction, cannot manufacture.
  let ceilingTimer: ReturnType<typeof setTimeout> | undefined;
  const cancelCeiling = () => {
    if (ceilingTimer !== undefined) clearTimeout(ceilingTimer);
    ceilingTimer = undefined;
  };
  const armCeiling = () => {
    cancelCeiling();
    if (!wiring.onIdle) return;
    ceilingTimer = setTimeout(() => {
      if (working()) {
        armCeiling();
        return;
      }
      void invoke("js_log", {
        message: `realtime ceiling reached: ${UNANSWERED_CEILING_MS}ms with no answered turn; microphone disarmed`,
      }).catch(() => undefined);
      cancelIdle();
      wiring.onIdle?.();
    }, UNANSWERED_CEILING_MS);
  };
  // Armed from the moment the socket exists, so a session that never earns a
  // single real turn still closes on its own.
  armCeiling();
  return {
    takePreroll,
    onAssistantText: (text) => {
      setPhase("speaking");
      options.onAssistantText?.(text);
    },
    // Only the new characters go to the speech queue: it keeps its own buffer,
    // cuts finished phrases off the front and speaks them while the rest of the
    // reply is still arriving.
    onAssistantDelta: (delta) => speech.push(delta),
    // Straight to the log the owner and I both read. Through `js_log` rather
    // than console, because console output from a Finder-launched bundle
    // reaches nothing afterwards — and a latency measurement nobody can retrieve
    // is the same as not having measured.
    onTurnTiming: (line) => {
      void options.invoke("js_log", { message: line }).catch(() => undefined);
    },
    onOwnerText: (text) => {
      ownerText.current = text;
      options.onOwnerText?.(text);
    },
    // The gate between "a sound happened" and "Eevee answers".
    //
    // `hasSubstantiveWords` is the old path's own test, reused rather than
    // rewritten: it already knows that "[inaudible]", "background noise",
    // "music", "um" and an empty string are not somebody talking to her.
    shouldAnswer: async (transcript, audio) => {
      // Silence outranks the transcript. A Whisper-family decoder handed a
      // quiet microphone does not return nothing — it returns its most probable
      // sentence, in any language it knows, and those are real words that no
      // wording test can catch. The microphone is the witness that can: if
      // nothing stood out from the room, nobody spoke, whatever came back.
      const silent = audio !== undefined && !turnHeldSpeech(audio);
      const heardWords = !silent && hasSubstantiveWords(transcript);
      // Both outcomes carry their numbers. The first version of this gate was
      // calibrated on a guess, rejected every turn he ever spoke, and left no
      // record of what his microphone actually measures — so the log could show
      // that something was wrong but not what to change it to. An accepted turn
      // is the only place the real speaking level is observable.
      const meter = audio
        ? ` [peak ${audio.peak.toFixed(4)} ambient ${audio.ambient.toFixed(4)} ratio ${
            (audio.peak / Math.max(audio.ambient, 1e-6)).toFixed(1)
          }]`
        : "";
      // The two local gates first, because they are free and they are the ones
      // that must keep working when the verifier does not.
      if (!heardWords) {
        void invoke("js_log", {
          message: `realtime ${
            silent ? "ignored a silent turn" : "ignored a wordless turn"
          }: ${JSON.stringify(transcript)}${meter}`,
        }).catch(() => undefined);
        return false;
      }

      // Emergency authorization owns this transcript before ordinary
      // cognition. The backend independently re-verifies the same PCM and
      // binds any affirmative answer to one recent challenge. Every result is
      // context-only here; even CONFIRMED means the sealed mock transport is
      // merely ready, never that this renderer performed an external action.
      const pendingEmergencyChallenge = emergencyChallengeId;
      try {
        const emergency = await invoke<RealtimeEmergencyVoiceTurnReceipt>(
          "emergency_process_voice_turn",
          {
            pcmBase64: audio?.pcm ?? "",
            rate: audio?.rate ?? 0,
            transcript,
            explicitlyInvoked: explicitlyInvokesEevee(transcript),
            challengeId: pendingEmergencyChallenge,
          },
        );
        options.onEmergencyState?.(emergency);
        const request = emergency.confirmation_request;
        if (request) {
          emergencyChallengeId = request.challenge_id;
          options.onEmergencyPrompt?.(request.prompt, request.channel);
          return false;
        }
        if (emergency.confirmation_result) {
          if (["confirmed", "cancelled", "expired", "ignored_wrong_state"].includes(
            emergency.confirmation_result,
          )) {
            emergencyChallengeId = null;
          }
          return false;
        }
        if (emergency.state === "CONFIRMATION_PENDING" || emergency.action_ready) return false;
      } catch (error) {
        void invoke("js_log", {
          message: `realtime emergency voice gate unavailable: ${String(error)}`,
        }).catch(() => undefined);
        // Once a challenge exists, its next transcript belongs exclusively to
        // authorization. A verifier outage must never reroute that transcript
        // into ordinary cognition; silence and backend expiry are fail-closed.
        if (pendingEmergencyChallenge !== null) return false;
      }

      // Was that HIM, was this live room audio, and was he talking to HER?
      //
      // This is the question no gate above can answer. A TikTok is loud, fluent
      // and grammatical, so it clears the meter and the wording test outright —
      // and with one microphone there is no direction to measure. The only
      // strongest property that separates a person talking on his phone from
      // him is whose voice it is. A separately reviewed source classifier can
      // also veto playback; both decisions live in Rust.
      //
      // No transcript-content veto. A wording test was tried here for one hour
      // and refused him at 184x the room ("What is going on Eevee?") while
      // admitting the advertisements it was added for — see `judge_turn`.
      let evaluated: Awaited<ReturnType<typeof observeAmbientAudioTurn>>;
      try {
        evaluated = await observeAmbientAudioTurn(invoke, {
          pcmBase64: audio?.pcm ?? "",
          rate: audio?.rate ?? 0,
          transcript,
          observedAtMs: Date.now(),
          // A realtime session exists only after an explicit wake/manual
          // invitation, but that invitation is still spent through the shared
          // state machine: human dialogue and thinking aloud can take the room
          // back without the open microphone answering them.
          explicitlyInvited: true,
          explicitEeveeInvocation: explicitlyInvokesEevee(transcript),
          selfDirectedMarkers: hasStrongSelfDirectedMarkers(transcript),
        });
      } catch (error) {
        void invoke("js_log", {
          message: `realtime ambient gate failed closed: ${String(error)}`,
        }).catch(() => undefined);
        return false;
      }
      const { judgement: judged, ambient: participation } = evaluated;
      const shouldAnswer = judged.answer && participation.decision.should_respond;
      const score = judged.score === null || judged.score === undefined
        ? ""
        : ` score ${judged.score.toFixed(3)}`;
      const note = judged.note ? ` — ${judged.note}` : "";
      void invoke("js_log", {
        message: `realtime ${shouldAnswer ? "answering" : "ignored"} (${judged.reason}, ${
          judged.status
        }, ${participation.decision.state}${score}): ${JSON.stringify(transcript)}${meter}${note}`,
      }).catch(() => undefined);
      // The only thing that buys more open microphone. A refused turn — noise,
      // a television, someone else's sentence — deliberately does not, which is
      // the whole reason this clock is separate from the follow-up window.
      if (shouldAnswer) armCeiling();
      return shouldAnswer;
    },
    // The property this whole change exists for: she yields while speaking,
    // not after finishing.
    onOwnerStartedSpeaking: () => {
      // Stop mid-word. The socket has already abandoned its own turn; waiting
      // for it to say so would put a round trip in the one place it must not be.
      speech.interrupt();
      setPhase("listening");
      // Everything queued was queued for a moment that has passed: he cut her
      // off, so a nudge or a headline waiting behind her sentence is stale by
      // definition, and saying it now is the behaviour he cut her off to stop.
      wiring.onOwnerInterrupted?.();
      // He is talking, so the room is his. Anything that was counting down
      // toward closing the microphone stops counting.
      cancelIdle();
      // His facts are from whenever this socket opened. Refresh them now, into
      // the second his own sentence buys us.
      wiring.refreshFacts?.();
    },
    onTurnComplete: (assistantText) => {
      // The log records every word he says and not one word of hers, which is
      // why "she called the tool and then said nothing" took a database query
      // and a guess to establish. A turn she finished should be visible from
      // the log alone.
      // Only a turn that said something. An empty response is not her
      // speaking, and a test already pins that nothing is written for one.
      if (assistantText.trim()) {
        void invoke("js_log", {
          message: `realtime said: ${JSON.stringify(assistantText.slice(0, 160))}`,
        }).catch(() => undefined);
      }
      // Whatever thought was left unfinished still gets spoken.
      speech.finish();
      const spoken = ownerText.current;
      // The durable record does not wait for the audio: it is about what was
      // said, not about when the speaker stopped.
      if (spoken && assistantText) {
        void invoke("record_realtime_exchange", {
          userText: spoken,
          assistantText,
        }).catch(() => undefined);
      } else if (spoken || assistantText) {
        // One side only, written as one side.
        //
        // This used to pass `"(spoken)"` as his half whenever a turn had no
        // owner text — an unprompted line of hers, a transcript that never
        // arrived — because the paired write demanded both and would reject an
        // empty one. So the price of recording something she said unprompted
        // was a line in his transcript reading "(spoken)" that he never said.
        // `record_transcript_line` writes one side, so neither half has to be
        // invented to keep the other.
        void invoke("record_transcript_line", {
          speaker: spoken ? "owner" : "eevee",
          text: spoken || assistantText,
        }).catch(() => undefined);
      }

      // EVERYTHING BELOW WAITS FOR THE AUDIO, NOT FOR THE TEXT.
      //
      // This is the whole reason Eevee talked over herself, four or five
      // voices deep, every time he opened the app.
      //
      // `onTurnComplete` fires when the SOCKET has finished sending text. In
      // this design that is nowhere near the end of her speaking: the text goes
      // into `RealtimeSpeechQueue`, which restyles each phrase through the LoRA
      // and then plays it through ElevenLabs. `speech.finish()` means "no more
      // text is coming", not "the speaker has stopped".
      //
      // So the old order announced the turn was over while she was still
      // mid-sentence — `setPhase("listening")` first, then `onExchange`, which
      // calls `speechQueue.finished()` and drains the next line straight into
      // her. The opening is four beats (greeting, overnight rundown, what she
      // took care of, suggestions), so opening the app started four
      // conversations at once. The phase guard I added to the drain could not
      // help: `setPhase("listening")` ran BEFORE `onExchange`, so by the time
      // the drain looked, she was already "not speaking".
      //
      // `RealtimeSpeechQueue.idle()` is the signal, and it has existed the
      // whole time — its own doc says "a shutdown path can await it to let the
      // current thought finish", and nothing awaited it anywhere.
      void audioSettled(speech).then(() => {
        setPhase("listening");
        // She has answered. If he says nothing more, the microphone closes
        // rather than staying open for whatever else is in the room. Started
        // here rather than above so the follow-up window measures silence, not
        // the tail of her own sentence.
        armIdle();
        options.onExchange?.(spoken, assistantText);
      });
    },
    onToolCall: async (name, args) => {
      // Held open across the call: see `workingSince`. A tool is the one kind
      // of silence that means she is busy rather than finished.
      workingSince = Date.now();
      const startedAt = Date.now();
      void invoke("js_log", { message: `realtime tool call: ${name}` }).catch(() => undefined);
      try {
        return await invoke<string>("realtime_invoke_tool", { name, arguments: args });
      } catch (cause) {
        // Reported to the model as a failed tool rather than thrown, so she can
        // say she could not find something out. A throw becomes a harness error
        // he never hears in her voice.
        return JSON.stringify({ status: "failed", error: String(cause) });
      } finally {
        workingSince = null;
        void invoke("js_log", {
          message: `realtime tool returned: ${name} after ${Date.now() - startedAt}ms`,
        }).catch(() => undefined);
        // Fresh windows from the moment the work landed, so the answer she is
        // about to give gets a full turn rather than the tail of the last one.
        armIdle();
      }
    },
    // `onTurnAudio` used to live here: a fire-and-forget `observe_turn_voice`
    // that ran AFTER the turn was accepted and therefore could never refuse
    // one. Both halves of what it did — pooling turns to learn from, and
    // scoring them once there is a print — now happen inside `judge_turn`,
    // before the answer, which is the only place either can matter. Keeping
    // this as well would pool every turn twice and quietly halve the variety in
    // a set whose whole job is to be varied.
    onError: (message) => {
      // Logged as well as stored. `setError` writes a state field nobody is
      // watching, so the one message that would have explained a silent turn —
      // "conversation already has an active response" — went nowhere at all
      // and cost most of a day.
      void invoke("js_log", { message: `realtime error: ${message}` }).catch(() => undefined);
      setError(message);
    },
    // Both clocks stop with the socket. A timer outliving the session it was
    // measuring would fire `onIdle` at whatever is open by then — which, on a
    // fast reconnect, is the *next* conversation.
    onClose: () => {
      cancelIdle();
      cancelCeiling();
      onClosed();
    },
    onLevel: (level) => options.onLevel?.(level),
  };
}

export function useRealtimeVoice(options: RealtimeVoiceOptions) {
  const [phase, setPhase] = useState<RealtimePhase>("off");
  const [error, setError] = useState<string | null>(null);
  const session = useRef<RealtimeSession | null>(null);
  // The last thing he said, held so a completed turn can be recorded as a pair.
  const lastOwnerText = useRef("");
  const held = useRef(options);
  // Updated in an effect rather than during render: the socket's callbacks
  // outlive any one render and must see the latest handlers, but writing a ref
  // while rendering is the pattern React's own lint rule exists to stop.
  useEffect(() => {
    held.current = options;
  });
  /**
   * When the facts in the live session were last refreshed.
   *
   * Throttled because `get_hermes_session_instructions` renders the whole
   * runtime picture — activity, incidents, screen — and he can open several
   * turns in a handful of seconds. Nothing in that picture changes meaningfully
   * inside the window, and a refresh per utterance would put a database read on
   * the path of every sentence he starts.
   */
  const factsRefreshedAt = useRef(0);

  const speechRef = useRef<RealtimeSpeechQueue | null>(null);
  /**
   * The speech queue, built on first use.
   *
   * Not during render: it holds a buffer that must survive every re-render, and
   * its callbacks read `held`, which is a ref — and refs are not for reading
   * while rendering. `start` runs from an event handler, so by the time this is
   * called the ref is safe to touch.
   */
  const speechQueue = useCallback(() => {
    if (speechRef.current === null) {
      speechRef.current = new RealtimeSpeechQueue({
        // The Rust chokepoint: address policy, then the rewrite LoRA, then the
        // figure guard, which hands back the grounded text unchanged whenever a
        // restyle invented or dropped a number.
        refine: async (phrase, opening) =>
          held.current
            .invoke<string>("validate_eevee_response", { assistantText: phrase, opening })
            .catch(() => phrase),
        speak: (phrase) => held.current.speak?.(phrase),
        stop: () => held.current.stopSpeaking?.(),
      });
    }
    return speechRef.current;
  }, []);

  const stop = useCallback(() => {
    session.current?.close();
    session.current = null;
    speechRef.current?.interrupt();
    setPhase("off");
  }, []);

  /**
   * Stop the line she is speaking, without closing anything.
   *
   * The narrow half of `stop`: the socket, the microphone and the session all
   * stay exactly as they are, and only the audio in flight is cut. Exists so an
   * urgent line can take the floor from an ordinary one — see
   * `SpeechQueue.wantsToCutIn` and `eevee.owner.interject`. Closing the session
   * to interject would end the conversation to make a remark in it.
   */
  const interruptSpeech = useCallback(() => {
    speechRef.current?.interrupt();
    held.current.stopSpeaking?.();
  }, []);

  /**
   * Whether the owner has switched the microphone off.
   *
   * Held as a ref as well as state because `start` is called from wake events
   * and effects that captured an older render, and a mute that only lived in
   * state would be honoured by the button and ignored by the wake word — which
   * is the worst of both, since he would have every reason to believe she was
   * off.
   */
  const [muted, setMuted] = useState(false);
  const mutedRef = useRef(false);

  /**
   * Turn the microphone off, or back on.
   *
   * Muting CLOSES the socket rather than ignoring what arrives on it. The
   * distinction is the entire value of the control: a session that stays open
   * and discards audio is still a live microphone streaming his room to a
   * vendor, and "muted" would be a claim he has no way to check. Closed is a
   * claim the operating system enforces — the recording indicator goes out.
   */
  const toggleMute = useCallback(() => {
    const next = !mutedRef.current;
    mutedRef.current = next;
    setMuted(next);
    void held.current
      .invoke("js_log", { message: `microphone ${next ? "muted" : "unmuted"} by the owner` })
      .catch(() => undefined);
    if (next) {
      session.current?.close();
      session.current = null;
      speechRef.current?.interrupt();
      // Whatever she was part-way through saying stops too. Muting her while
      // she is mid-sentence and having her finish it is not muting.
      held.current.stopSpeaking?.();
      setPhase("off");
    }
    // Unmuting deliberately does NOT reopen the socket. It restores her ability
    // to be summoned; it does not summon her. Coming back from mute into a live
    // microphone is the surprise the control exists to prevent.
  }, []);

  const start = useCallback(async () => {
    // Checked through the ref, so a stale closure cannot reopen a microphone he
    // switched off. This is the line that makes the wake word obey the button.
    if (mutedRef.current) return false;
    if (session.current) return true;
    setPhase("connecting");
    setError(null);
    const { invoke } = held.current;
    try {
      // Order matters only in that all three are needed before the socket is
      // worth opening: a session with no instructions is not Eevee, and one
      // with no tools is a chatbot.
      const [credential, tools, instructions] = await Promise.all([
        invoke<RealtimeCredential>("realtime_voice_credential"),
        invoke<RealtimeTool[]>("realtime_voice_tools"),
        invoke<string>("get_hermes_session_instructions"),
      ]);
      const opened = await openRealtimeSession(
        credential,
        instructions,
        tools,
        buildRealtimeHandlers({
          takePreroll: () => held.current.takePreroll?.() ?? null,
          invoke,
          setPhase,
          setError,
          onClosed: () => {
            session.current = null;
            setPhase("off");
            held.current.onDisarmed?.("closed");
          },
          ownerText: lastOwnerText,
          options: held.current,
          speech: speechQueue(),
          // The mic closes itself when he has stopped talking to her. See
          // FOLLOW_UP_WINDOW_MS: the cascade always did this and the realtime
          // path never did, which is why a room with the television on could
          // hold her attention indefinitely.
          onIdle: () => {
            session.current?.close();
            session.current = null;
            setPhase("off");
            held.current.onDisarmed?.("idle");
          },
          onOwnerInterrupted: () => held.current.onOwnerInterrupted?.(),
          refreshFacts: () => {
            const now = Date.now();
            if (now - factsRefreshedAt.current < FACTS_REFRESH_MIN_MS) return;
            factsRefreshedAt.current = now;
            // Fire and forget. Stale facts are a worse Eevee; an Eevee who
            // stops mid-sentence because a database read was slow is a broken
            // one, so nothing here is ever awaited or allowed to throw.
            void invoke<string>("get_hermes_session_instructions")
              .then((fresh) => session.current?.updateInstructions(fresh))
              .catch(() => undefined);
          },
        }),
      );
      // The facts sent with the session config are current as of this instant.
      factsRefreshedAt.current = Date.now();
      session.current = opened;
      setPhase("listening");
      return true;
    } catch (cause) {
      const message = cause instanceof Error ? cause.message : String(cause);
      setPhase("failed");
      setError(message);
      held.current.onUnavailable?.(message);
      return false;
    }
  }, [speechQueue]);

  const sendText = useCallback((text: string) => {
    // Typed input goes down the same socket, so a typed question and a spoken
    // one reach the same conversation with the same history behind them.
    if (!session.current?.open) return false;
    lastOwnerText.current = text;
    session.current.sendText(text);
    return true;
  }, []);

  /**
   * Send an instruction Eevee gave herself, without pretending he said it.
   *
   * The greeting brief and the care nudge are Eevee's own prompts to herself.
   * Routing them through `sendText` stamped `lastOwnerText`, and that ref is
   * what `onTurnComplete` writes to the durable record as `userText` — so every
   * unprompted line Eevee spoke was filed as something the owner had said. He
   * would have found "He just summoned you and has not said anything yet..."
   * quoted back to him as his own words.
   *
   * Exactly the attribution bug `decideTranscript` was written to fix this
   * morning, reintroduced through a different door the same afternoon.
   */
  /**
   * Hand the session the audio from just before it existed.
   *
   * Returns false when there is no open socket to hand it to, so the caller
   * can say so rather than assume it landed.
   */
  const sendPreroll = useCallback((base64Pcm: string) => {
    if (!session.current?.open || !base64Pcm) return false;
    session.current.sendPrerollAudio(base64Pcm);
    return true;
  }, []);

  const sendBrief = useCallback((text: string) => {
    if (!session.current?.open) return false;
    // `sendText` refuses while a response is still open, and the drain reads
    // this as "put it back and try again". Reporting success regardless would
    // hand the line to a socket that dropped it.
    return session.current.sendText(text);
  }, []);

  useEffect(() => () => session.current?.close(), []);

  const active = phase === "listening" || phase === "speaking";
  // Whether there is a mouth to speak through — which is not the same question
  // as whether the microphone is armed, and reporting the second as the first
  // is why she almost never said anything unprompted.
  //
  // This sent `active`: true only while a voice session was listening or
  // speaking. Every proactive path in the runtime is gated on it —
  // `run_deputy_tick`, `run_owner_return_tick`, `run_work_watch_tick_if_due`,
  // `run_reminder_tick`, `run_care_nudge_tick` — so with the app open and the
  // mic closed, which is most of the day, the runtime noticed things, decided
  // they were worth saying, marked the occasion spent, and the sentence was
  // thrown away. The owner asked for an assistant that checks in and
  // interrupts; the machinery to do it was complete and speaking into a
  // hang-up.
  //
  // Her voice does not go out through the microphone. It is rendered by
  // ElevenLabs and played by the app's own speaker path, which works whenever
  // the window is up. So the honest answer to "can she be heard" is yes,
  // whenever this component is mounted.
  //
  // The reason the flag exists is untouched: `run_care_nudge_tick` claims a
  // nudge's occasion in the database at evaluation, so asking when nothing can
  // speak burns it permanently. That is still exactly what this prevents — it
  // just no longer counts a closed microphone as nothing being able to speak.
  // Whether she SHOULD speak right now remains quiet hours' decision, which is
  // the gate that was always meant to answer it.
  useEffect(() => {
    void options.invoke("set_voice_surface_open", { open: true }).catch(() => undefined);
    return () => {
      void options.invoke("set_voice_surface_open", { open: false }).catch(() => undefined);
    };
  }, [options]);

  return {
    phase,
    error,
    start,
    stop,
    sendText,
    sendBrief,
    sendPreroll,
    interruptSpeech,
    active,
    muted,
    toggleMute,
  };
}
