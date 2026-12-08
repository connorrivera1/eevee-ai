import { describe, expect, it, vi } from "vitest";
import {
  AMBIENT_PARTICIPATION_WINDOW_MS,
  AmbientListeningController,
  type AmbientListeningDependencies,
  type AmbientListeningSnapshot,
} from "./ambientListening";
import type { LocalTranscriptionOptions } from "./localTranscription";
import type { ScribeHandlers } from "./hermesVoice";

function harness(now = 1_000) {
  let microphoneHandlers: ScribeHandlers | undefined;
  let transcriptionOptions: LocalTranscriptionOptions | undefined;
  let observed: { pcm: ArrayBuffer; rms: number } | undefined;
  const timers: Array<{ callback: () => void; delayMs: number }> = [];
  const close = vi.fn(() => microphoneHandlers?.onClose());
  const clearTimer = vi.fn();
  const states: AmbientListeningSnapshot[] = [];
  const addressed = vi.fn();
  const emergency = vi.fn();
  const interruption = vi.fn(() => true);
  const reflex = vi.fn();
  const log = vi.fn();

  const dependencies: AmbientListeningDependencies = {
    connectMicrophone: (handlers) => {
      microphoneHandlers = handlers;
      return { close };
    },
    createTranscriber: (options) => {
      transcriptionOptions = options;
      return {
        start: vi.fn(),
        stop: vi.fn(),
        observe: (pcm, rms) => {
          observed = { pcm, rms };
        },
      };
    },
    setTimer: (callback, delayMs) => {
      timers.push({ callback, delayMs });
      return timers.length + 6;
    },
    clearTimer,
  };
  const controller = new AmbientListeningController(
    {
      invoke: vi.fn(),
      onAddressedTurn: addressed,
      onEmergencyPrompt: emergency,
      onInterruptionPrompt: interruption,
      onInputChunk: reflex,
      onState: (snapshot) => states.push(snapshot),
      log,
      now: () => now,
    },
    dependencies,
  );
  return {
    controller,
    states,
    addressed,
    emergency,
    interruption,
    reflex,
    log,
    close,
    clearTimer,
    get microphoneHandlers() {
      return microphoneHandlers;
    },
    get transcriptionOptions() {
      return transcriptionOptions;
    },
    get observed() {
      return observed;
    },
    fireTimer: (delayMs: number) => {
      for (let index = timers.length - 1; index >= 0; index -= 1) {
        if (timers[index]?.delayMs === delayMs) {
          timers[index]?.callback();
          return;
        }
      }
    },
  };
}

describe("AmbientListeningController", () => {
  it("rejects absent or expired consent without opening the microphone", () => {
    const test = harness();

    expect(test.controller.start(1_000)).toBe(false);
    expect(test.controller.current()).toEqual({
      phase: "error",
      expiresAtUnixMs: null,
      error: "Room-context consent is absent or expired.",
    });
    expect(test.microphoneHandlers).toBeUndefined();
  });

  it("opens local capture, forwards chunks, and never marks ambient speech invited", () => {
    const test = harness();
    expect(test.controller.start(61_000)).toBe(true);
    expect(test.controller.current().phase).toBe("starting");

    test.microphoneHandlers?.onStarted();
    expect(test.controller.current()).toEqual({
      phase: "listening",
      expiresAtUnixMs: 61_000,
      error: null,
    });
    expect(test.transcriptionOptions?.isExplicitlyInvited?.()).toBe(false);
    expect(test.transcriptionOptions?.streamingInterruptionEnabled).toBe(true);

    const pcm = new ArrayBuffer(8);
    test.microphoneHandlers?.onInputChunk(pcm, 0.25);
    expect(test.observed).toEqual({ pcm, rms: 0.25 });
    expect(test.reflex).toHaveBeenCalledWith(pcm, 0.25);
  });

  it("delivers only transcriber-approved addressed turns and canonical emergency prompts", async () => {
    const test = harness();
    test.controller.start(61_000);

    test.transcriptionOptions?.onCommitted("Eevee, look at this", "local", true);
    test.transcriptionOptions?.onEmergencyPrompt?.("Are you sure?");
    await Promise.resolve();

    expect(test.addressed).toHaveBeenCalledWith("Eevee, look at this");
    expect(test.emergency).toHaveBeenCalledWith("Are you sure?");
    expect(test.transcriptionOptions?.isExplicitlyInvited?.()).toBe(true);

    test.fireTimer(AMBIENT_PARTICIPATION_WINDOW_MS);
    expect(test.transcriptionOptions?.isExplicitlyInvited?.()).toBe(false);
  });

  it("starts a transcriber-approved reflex phrase synchronously", () => {
    const test = harness();
    test.controller.start(61_000);

    expect(test.transcriptionOptions?.onInterruptionPrompt?.("Connor—hold up."))
      .toBe(true);
    expect(test.interruption).toHaveBeenCalledWith("Connor—hold up.");

    test.interruption.mockImplementationOnce(() => {
      throw new Error("reflex mouth unavailable");
    });
    expect(test.transcriptionOptions?.onInterruptionPrompt?.("Boss—before you do that."))
      .toBe(false);
    expect(test.log).toHaveBeenCalledWith(
      expect.stringContaining("reflex mouth unavailable"),
    );
  });

  it("fails closed if the backend emergency challenge cannot be delivered", async () => {
    const test = harness();
    test.emergency.mockRejectedValueOnce(new Error("speech path unavailable"));
    test.controller.start(61_000);
    test.microphoneHandlers?.onStarted();

    test.transcriptionOptions?.onEmergencyPrompt?.("Are you sure?");

    await vi.waitFor(() => expect(test.controller.current().phase).toBe("error"));
    expect(test.controller.current().error).toContain("speech path unavailable");
    expect(test.close).toHaveBeenCalledTimes(1);
  });

  it("contains a synchronous addressed-turn delivery failure", async () => {
    const test = harness();
    test.addressed.mockImplementationOnce(() => {
      throw new Error("conversation path unavailable");
    });
    test.controller.start(61_000);

    expect(() => {
      test.transcriptionOptions?.onCommitted("Eevee?", "local", true);
    }).not.toThrow();
    await vi.waitFor(() => {
      expect(test.log).toHaveBeenCalledWith(
        expect.stringContaining("conversation path unavailable"),
      );
    });
    expect(test.controller.current().phase).toBe("starting");
  });

  it("closes physical capture exactly when consent expires", () => {
    const test = harness();
    test.controller.start(61_000);
    test.microphoneHandlers?.onStarted();

    test.fireTimer(60_000);

    expect(test.close).toHaveBeenCalledTimes(1);
    expect(test.controller.current()).toEqual({
      phase: "off",
      expiresAtUnixMs: null,
      error: null,
    });
    expect(test.log).toHaveBeenCalledWith(
      "ambient listening stopped when consent expired",
    );
  });

  it("fails closed on capture errors and ignores late callbacks", () => {
    const test = harness();
    test.controller.start(61_000);
    const handlers = test.microphoneHandlers;

    handlers?.onError("microphone denied");
    handlers?.onStarted();

    expect(test.controller.current()).toEqual({
      phase: "error",
      expiresAtUnixMs: null,
      error: "microphone denied",
    });
    expect(test.close).toHaveBeenCalledTimes(1);
    expect(test.clearTimer).toHaveBeenCalledWith(7);
  });

  it("renews consent without opening a second microphone", () => {
    const test = harness();
    test.controller.start(61_000);
    const handlers = test.microphoneHandlers;
    handlers?.onStarted();

    expect(test.controller.start(121_000)).toBe(true);

    expect(test.microphoneHandlers).toBe(handlers);
    expect(test.close).not.toHaveBeenCalled();
    expect(test.controller.current().expiresAtUnixMs).toBe(121_000);
  });
});
