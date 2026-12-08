/**
 * Speaking without sending her words to anybody — the TTS half of Phase 10.
 *
 * # What this is
 *
 * A second `SpeechPlayer` that synthesizes on the resident Kokoro server at
 * `127.0.0.1:8179` (see `script/eevee-tts-server.py`) instead of the
 * ElevenLabs websocket. Same interface, same audio graph shape
 * (sources → gain → analyser → speakers) so ducking and the HUD level meter
 * behave identically whichever voice is speaking.
 *
 * # The flag, and why it defaults OFF
 *
 * The owner has not heard the local voice yet. Kokoro's `af_heart` is a good
 * default register but it is not a clone of her ElevenLabs voice — no samples
 * of that voice exist on this machine to clone from — so the switch is his to
 * flip after a listening test, not ours to flip for him:
 *
 *     localStorage.setItem("eevee.localTts", "on")    // devtools, instant
 *     VITE_EEVEE_LOCAL_TTS=1                          // build-time
 *
 * Everything on the ElevenLabs path is untouched when the flag is off.
 *
 * # Why the token is stubbed rather than the call sites forked
 *
 * Every place that speaks first asks the Rust gateway for a single-use
 * ElevenLabs token — a network round trip that would keep the "local" path
 * cloud-dependent. `fetchSpeechToken` swallows that: with the flag on it
 * resolves immediately with a loopback marker token the local player ignores,
 * so the call sites keep one shape and the flag decides everything.
 */

import type { ElevenLabsRealtimeToken, SpeechPlayer, SpeechStream } from "./hermesVoice";

/** Loopback port of Kokoro; whisper owns 8177 and local Presence owns 8178. */
export const LOCAL_TTS_BASE_URL = "http://127.0.0.1:8179";

const FLAG_KEY = "eevee.localTts";

/**
 * The ceiling on one local synthesis request.
 *
 * Generous next to the ~0.6s measurement for the same reason the STT side's
 * is: the number that matters is the one where a wedged helper stops holding
 * a turn open. Past this the phrase fails, `end()` rejects, and the session's
 * existing error handling does what it always did.
 */
const SYNTHESIS_TIMEOUT_MS = 15_000;

/** Mirrors the ElevenLabs player's fade so ducking feels identical. */
const DUCK_FADE_SECONDS = 0.04;

/** Is the local voice switched on? Default is emphatically off. */
export function localTtsEnabled(): boolean {
  try {
    if (typeof localStorage !== "undefined" && localStorage.getItem(FLAG_KEY) === "on") {
      return true;
    }
  } catch {
    // Storage can be unavailable (some webview states); that means "off".
  }
  return import.meta.env?.VITE_EEVEE_LOCAL_TTS === "1";
}

/**
 * The marker token the local path hands to call sites that expect one.
 *
 * Never sent anywhere: `LocalTtsSpeechPlayer` ignores it, and the assertion
 * helpers in `hermesVoice` only check `tokenType`, which is honest here —
 * this authorizes a TTS stream, just a loopback one.
 */
export function localSpeechToken(): ElevenLabsRealtimeToken {
  return {
    token: "local",
    tokenType: "tts_websocket",
    voiceId: "local-kokoro",
    ttsModel: "kokoro-v1.0",
    transcriptionModel: "",
  };
}

type Invoke = <T>(command: string, args?: Record<string, unknown>) => Promise<T>;

interface LocalTtsStatus {
  available: boolean;
  port: number;
  detail?: string | null;
}

/**
 * One shape for "get me permission to speak": the gateway's single-use
 * ElevenLabs token normally, an immediate loopback marker when the local
 * voice is on. The flag is read per call so flipping it in devtools takes
 * effect on the very next sentence.
 */
export async function fetchSpeechToken(invoke: Invoke): Promise<ElevenLabsRealtimeToken> {
  if (localTtsEnabled()) {
    const status = await invoke<LocalTtsStatus>("ensure_local_tts");
    if (!status.available) {
      throw new Error(status.detail || "The local voice helper is unavailable");
    }
    return localSpeechToken();
  }
  return invoke<ElevenLabsRealtimeToken>("elevenlabs_realtime_token", {
    tokenType: "tts_websocket",
  });
}

class LocalSpeechCancelledError extends Error {
  constructor() {
    super("Speech cancelled");
    this.name = "SpeechCancelledError";
  }
}

/**
 * Plays phrases synthesized by the resident local server.
 *
 * # How it stays gapless
 *
 * Each pushed phrase starts its fetch immediately — synthesis of phrase N+1
 * overlaps playback of phrase N — while a promise chain serialises only the
 * *scheduling*, so decoded audio is appended at `nextStartTime` in push
 * order no matter which fetch finishes first. This is the same contract the
 * ElevenLabs player gets from its websocket ordering, rebuilt over HTTP.
 *
 * # Interruption
 *
 * Same generation discipline as the ElevenLabs player: `stop()` bumps the
 * generation and aborts in-flight fetches, so a phrase that finishes
 * synthesizing after he interrupted is dropped on arrival instead of spoken
 * out of context.
 */
export class LocalTtsSpeechPlayer implements SpeechPlayer {
  private context?: AudioContext;
  private analyser?: AnalyserNode;
  private gain?: GainNode;
  private sources = new Set<AudioBufferSourceNode>();
  private aborters = new Set<AbortController>();
  private nextStartTime = 0;
  private levelTimer?: number;
  private rejectCurrent?: (error: Error) => void;
  private generation = 0;

  constructor(private readonly baseUrl: string = LOCAL_TTS_BASE_URL) {}

  get speaking(): boolean {
    return Boolean(this.context);
  }

  speak(
    text: string,
    token: ElevenLabsRealtimeToken,
    onAudioLevel: (level: number) => void,
    onAudioStarted?: () => void,
  ): Promise<void> {
    const stream = this.openStream(token, onAudioLevel, onAudioStarted);
    stream.push(text);
    return stream.end();
  }

  openStream(
    _token: ElevenLabsRealtimeToken,
    onAudioLevel: (level: number) => void,
    onAudioStarted?: () => void,
  ): SpeechStream {
    this.stop();
    const generation = ++this.generation;
    const context = new AudioContext();
    const analyser = context.createAnalyser();
    analyser.fftSize = 256;
    // sources -> gain -> analyser -> speakers, exactly like the ElevenLabs
    // player, so the HUD meter shows what the owner actually hears.
    const gain = context.createGain();
    gain.gain.value = 1;
    gain.connect(analyser);
    analyser.connect(context.destination);
    this.context = context;
    this.analyser = analyser;
    this.gain = gain;
    this.nextStartTime = context.currentTime;
    this.startLevelMeter(onAudioLevel, generation);

    let scheduling: Promise<void> = Promise.resolve();
    const drained: Promise<void>[] = [];
    let failure: Error | undefined;
    let audioStartedNotified = false;
    let cancelled = false;
    this.rejectCurrent = (error) => {
      cancelled = true;
      failure = failure ?? error;
    };

    const synthesize = async (phrase: string): Promise<ArrayBuffer> => {
      const aborter = new AbortController();
      this.aborters.add(aborter);
      const timeout = setTimeout(() => aborter.abort(), SYNTHESIS_TIMEOUT_MS);
      try {
        const response = await fetch(`${this.baseUrl}/tts`, {
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify({ text: phrase }),
          signal: aborter.signal,
        });
        if (!response.ok) {
          throw new Error(`Local TTS refused the phrase (${response.status}).`);
        }
        return await response.arrayBuffer();
      } finally {
        clearTimeout(timeout);
        this.aborters.delete(aborter);
      }
    };

    const schedule = (buffer: AudioBuffer) => {
      if (this.generation !== generation || cancelled) return;
      const node = context.createBufferSource();
      node.buffer = buffer;
      node.connect(gain);
      const startAt = Math.max(context.currentTime, this.nextStartTime);
      this.nextStartTime = startAt + buffer.duration;
      this.sources.add(node);
      drained.push(new Promise<void>((resolve) => {
        node.addEventListener("ended", () => {
          this.sources.delete(node);
          resolve();
        }, { once: true });
      }));
      node.start(startAt);
      if (!audioStartedNotified) {
        audioStartedNotified = true;
        onAudioStarted?.();
      }
    };

    const push = (phrase: string) => {
      const trimmed = phrase.trim();
      if (!trimmed || this.generation !== generation || cancelled || failure) return;
      // Fetch starts now; only the scheduling is serialised, so synthesis of
      // the next phrase overlaps playback of this one.
      const wav = synthesize(trimmed);
      wav.catch(() => undefined); // observed again inside the chain
      scheduling = scheduling.then(async () => {
        if (this.generation !== generation || cancelled || failure) return;
        try {
          const bytes = await wav;
          if (this.generation !== generation || cancelled) return;
          if (context.state === "suspended") await context.resume();
          const buffer = await context.decodeAudioData(bytes);
          schedule(buffer);
        } catch (error) {
          if (cancelled || failure) return;
          failure = error instanceof Error ? error : new Error("Local TTS synthesis failed.");
        }
      });
    };

    const end = async (): Promise<void> => {
      await scheduling;
      await Promise.all(drained);
      if (this.generation === generation) {
        this.teardown();
      }
      if (failure) throw failure;
    };

    return { push, end: () => end() };
  }

  /** Same reversible barge-in response as the ElevenLabs player. */
  duck(level: number): void {
    const gain = this.gain;
    const context = this.context;
    if (!gain || !context) return;
    const target = Math.max(0, Math.min(1, level));
    gain.gain.cancelScheduledValues(context.currentTime);
    gain.gain.setTargetAtTime(target, context.currentTime, DUCK_FADE_SECONDS);
  }

  stop(): void {
    const reject = this.rejectCurrent;
    this.rejectCurrent = undefined;
    reject?.(new LocalSpeechCancelledError());
    this.generation += 1;
    for (const aborter of this.aborters) aborter.abort();
    this.aborters.clear();
    this.teardown();
  }

  private teardown(): void {
    if (this.levelTimer !== undefined) window.clearInterval(this.levelTimer);
    this.levelTimer = undefined;
    for (const source of this.sources) {
      try {
        source.stop();
      } catch {
        // A source that already drained is harmless.
      }
    }
    this.sources.clear();
    void this.context?.close().catch(() => undefined);
    this.context = undefined;
    this.analyser = undefined;
    this.gain = undefined;
    this.rejectCurrent = undefined;
  }

  private startLevelMeter(onAudioLevel: (level: number) => void, generation: number) {
    const samples = new Uint8Array(128);
    this.levelTimer = window.setInterval(() => {
      if (this.generation !== generation || !this.analyser) return;
      this.analyser.getByteTimeDomainData(samples);
      let power = 0;
      for (const sample of samples) {
        const centered = (sample - 128) / 128;
        power += centered * centered;
      }
      onAudioLevel(Math.min(1, Math.sqrt(power / samples.length) * 4));
    }, 33);
  }
}

/**
 * The player the session should use right now: local when the flag is on,
 * ElevenLabs otherwise. Read at construction time — a fresh player is built
 * per connection, so flipping the flag takes effect on the next session.
 */
export function createConfiguredSpeechPlayer(
  createElevenLabs: () => SpeechPlayer,
): SpeechPlayer {
  return localTtsEnabled() ? new LocalTtsSpeechPlayer() : createElevenLabs();
}
