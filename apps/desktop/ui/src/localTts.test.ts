import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  fetchSpeechToken,
  LocalTtsSpeechPlayer,
  localSpeechToken,
  localTtsEnabled,
} from "./localTts";

const FLAG_KEY = "eevee.localTts";

// The suite runs in a node environment: the storage and window the module
// reads are stubbed here, the same way hermesVoice.test.ts stubs WebAudio.
beforeEach(() => {
  const backing = new Map<string, string>();
  vi.stubGlobal("localStorage", {
    getItem: (key: string) => backing.get(key) ?? null,
    setItem: (key: string, value: string) => void backing.set(key, value),
    removeItem: (key: string) => void backing.delete(key),
  });
  vi.stubGlobal("window", {
    setInterval: (handler: () => void, ms: number) => setInterval(handler, ms),
    clearInterval: (id: ReturnType<typeof setInterval>) => clearInterval(id),
  });
});

afterEach(() => {
  vi.unstubAllGlobals();
});

describe("localTtsEnabled", () => {
  it("is off by default — the owner flips it, not us", () => {
    expect(localTtsEnabled()).toBe(false);
  });

  it("turns on via localStorage", () => {
    localStorage.setItem(FLAG_KEY, "on");
    expect(localTtsEnabled()).toBe(true);
  });

  it("treats any other stored value as off", () => {
    localStorage.setItem(FLAG_KEY, "true");
    expect(localTtsEnabled()).toBe(false);
  });
});

describe("fetchSpeechToken", () => {
  it("asks the gateway for an ElevenLabs token when the flag is off", async () => {
    const invoke = vi.fn().mockResolvedValue({ token: "cloud" });
    const token = await fetchSpeechToken(invoke);
    expect(invoke).toHaveBeenCalledWith("elevenlabs_realtime_token", {
      tokenType: "tts_websocket",
    });
    expect(token).toEqual({ token: "cloud" });
  });

  it("warms the resident helper and skips the cloud when the flag is on", async () => {
    localStorage.setItem(FLAG_KEY, "on");
    const invoke = vi.fn().mockResolvedValue({ available: true, port: 8179 });
    const token = await fetchSpeechToken(invoke);
    expect(invoke).toHaveBeenCalledWith("ensure_local_tts");
    expect(token).toEqual(localSpeechToken());
    expect(token.tokenType).toBe("tts_websocket");
  });

  it("reports an honest local failure instead of pretending speech started", async () => {
    localStorage.setItem(FLAG_KEY, "on");
    const invoke = vi.fn().mockResolvedValue({
      available: false,
      port: 8179,
      detail: "the local voice model is missing",
    });
    await expect(fetchSpeechToken(invoke)).rejects.toThrow(
      "the local voice model is missing",
    );
  });
});

/** A controllable stand-in for the WebAudio graph. */
interface FakeSource {
  buffer: { tag: string; duration: number } | null;
  startedAt?: number;
  endedListener?: () => void;
}

function fakeAudioWorld() {
  const started: FakeSource[] = [];
  const context = {
    currentTime: 0,
    state: "running",
    destination: {},
    resume: vi.fn().mockResolvedValue(undefined),
    close: vi.fn().mockResolvedValue(undefined),
    createAnalyser: () => ({
      fftSize: 0,
      connect: vi.fn(),
      getByteTimeDomainData: vi.fn(),
    }),
    createGain: () => ({
      gain: {
        value: 1,
        cancelScheduledValues: vi.fn(),
        setTargetAtTime: vi.fn(),
      },
      connect: vi.fn(),
    }),
    createBufferSource: (): FakeSource & Record<string, unknown> => {
      const source: FakeSource & Record<string, unknown> = {
        buffer: null,
        connect: vi.fn(),
        stop: vi.fn(),
        addEventListener: (name: string, listener: () => void) => {
          if (name === "ended") source.endedListener = listener;
        },
        start: (at: number) => {
          source.startedAt = at;
          started.push(source);
        },
      };
      return source;
    },
    decodeAudioData: (bytes: ArrayBuffer) => Promise.resolve({
      tag: new TextDecoder().decode(bytes),
      duration: 1,
    }),
  };
  vi.stubGlobal("AudioContext", function AudioContextStub(this: unknown) {
    return context;
  } as unknown as typeof AudioContext);
  return { context, started };
}

function wavResponse(tag: string): Response {
  return {
    ok: true,
    status: 200,
    arrayBuffer: () => Promise.resolve(new TextEncoder().encode(tag).buffer),
  } as unknown as Response;
}

describe("LocalTtsSpeechPlayer", () => {
  beforeEach(() => {
    localStorage.setItem(FLAG_KEY, "on");
  });

  it("plays phrases in push order even when synthesis finishes out of order", async () => {
    const { started } = fakeAudioWorld();
    let releaseFirst: (response: Response) => void = () => undefined;
    const fetchMock = vi.fn()
      // First phrase: a fetch we hold open until the second has resolved.
      .mockImplementationOnce(() => new Promise<Response>((resolve) => {
        releaseFirst = resolve;
      }))
      .mockImplementationOnce(() => Promise.resolve(wavResponse("second")));
    vi.stubGlobal("fetch", fetchMock);

    const levels: number[] = [];
    let audioStarts = 0;
    const player = new LocalTtsSpeechPlayer("http://127.0.0.1:8179");
    const stream = player.openStream(
      localSpeechToken(),
      (level) => levels.push(level),
      () => { audioStarts += 1; },
    );
    stream.push("First phrase.");
    stream.push("Second phrase.");
    // Both syntheses are in flight at once — that is the pipelining.
    expect(fetchMock).toHaveBeenCalledTimes(2);
    releaseFirst(wavResponse("first"));

    const done = stream.end();
    // Let the scheduling chain drain, then finish playback.
    await vi.waitFor(() => expect(started).toHaveLength(2));
    expect(started.map((source) => source.buffer?.tag)).toEqual(["first", "second"]);
    // Gapless: the second starts where the first ends.
    expect(started[1].startedAt).toBe((started[0].startedAt ?? 0) + 1);
    expect(audioStarts).toBe(1);
    for (const source of started) source.endedListener?.();
    await done;
    expect(player.speaking).toBe(false);
  });

  it("rejects end() when the resident server refuses a phrase", async () => {
    fakeAudioWorld();
    vi.stubGlobal("fetch", vi.fn().mockResolvedValue({
      ok: false,
      status: 500,
    } as unknown as Response));
    const player = new LocalTtsSpeechPlayer("http://127.0.0.1:8179");
    const stream = player.openStream(localSpeechToken(), () => undefined);
    stream.push("Doomed phrase.");
    await expect(stream.end()).rejects.toThrow(/Local TTS refused/);
  });

  it("stop() silences everything and drops phrases still in flight", async () => {
    const { started } = fakeAudioWorld();
    let release: (response: Response) => void = () => undefined;
    vi.stubGlobal("fetch", vi.fn().mockImplementation(
      () => new Promise<Response>((resolve) => { release = resolve; }),
    ));
    const player = new LocalTtsSpeechPlayer("http://127.0.0.1:8179");
    const stream = player.openStream(localSpeechToken(), () => undefined);
    stream.push("Interrupted before synthesis returned.");
    player.stop();
    release(wavResponse("late"));
    await stream.end().catch(() => undefined);
    // The late phrase must never reach the speakers.
    expect(started).toHaveLength(0);
    expect(player.speaking).toBe(false);
  });
});
