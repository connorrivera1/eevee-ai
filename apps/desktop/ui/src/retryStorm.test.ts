import { afterEach, describe, expect, it, vi } from "vitest";
import { openRealtimeSession, type RealtimeTool } from "./realtimeVoice";
import type { RealtimeHandlers } from "./realtimeVoice";
import {
  UNPROMPTED_START_RETRY_MS,
  shouldAttemptUnpromptedStart,
} from "./useEeveeRuntime";

/**
 * The retry storm, pinned at both of its joints.
 *
 * Found by Eevee in her own log and written into her journal as "noise hiding
 * signal": 235 identical "unavailable" lines in one second, and a 232-line
 * burst of "ceiling reached" exactly four minutes later. Two defects made it:
 * the speech drain re-tried a failing open on every phase flip with no
 * backoff, and every failed open leaked its ceiling timer because `teardown`
 * set `closed` before the socket's close listener — the one caller of
 * `handlers.onClose` — ever looked.
 */
describe("a failed open dies completely", () => {
  const realWebSocket = globalThis.WebSocket;
  afterEach(() => {
    globalThis.WebSocket = realWebSocket;
    vi.useRealTimers();
  });

  function handlerSpies(): { handlers: RealtimeHandlers; closes: () => number } {
    let closed = 0;
    const handlers = {
      onAssistantText: () => undefined,
      onOwnerText: () => undefined,
      shouldAnswer: async () => false,
      onOwnerStartedSpeaking: () => undefined,
      onTurnComplete: () => undefined,
      onToolCall: async () => "",
      onError: () => undefined,
      onClose: () => {
        closed += 1;
      },
    } as unknown as RealtimeHandlers;
    return { handlers, closes: () => closed };
  }

  it("calls handlers.onClose when the socket cannot connect", async () => {
    // A stub socket that errors instead of opening — the storm's exact shape,
    // "Eevee could not reach the realtime voice service."
    class FailingSocket {
      listeners = new Map<string, Array<() => void>>();
      readyState = 0;
      constructor() {
        queueMicrotask(() => {
          for (const listener of this.listeners.get("error") ?? []) listener();
          // Browsers fire close after error even for sockets that never
          // opened; the bug was that by then `closed` was already true and
          // the close listener returned without cancelling anything.
          for (const listener of this.listeners.get("close") ?? []) listener();
        });
      }
      addEventListener(name: string, listener: () => void) {
        const bucket = this.listeners.get(name) ?? [];
        bucket.push(listener);
        this.listeners.set(name, bucket);
      }
      send() {}
      close() {
        this.readyState = 3;
      }
    }
    globalThis.WebSocket = FailingSocket as unknown as typeof WebSocket;

    const { handlers, closes } = handlerSpies();
    const tools: RealtimeTool[] = [];
    await expect(
      openRealtimeSession(
        { value: "ek_test", expires_at: Date.now() / 1000 + 300, model: "m" },
        "instructions",
        tools,
        handlers,
      ),
    ).rejects.toThrow(/could not reach/);

    // Exactly once: the failure path calls it deliberately, and the close
    // event that follows finds `closed` set and stays quiet. Zero is the
    // leak this test exists to prevent; two would double-run everything
    // `onClose` cancels.
    expect(closes()).toBe(1);
  });
});

describe("the drain's retry is paced", () => {
  it("allows the first attempt and refuses the hammer", () => {
    expect(shouldAttemptUnpromptedStart(1_000, null)).toBe(true);
    // The storm's cadence: another try milliseconds later.
    expect(shouldAttemptUnpromptedStart(1_004, 1_000)).toBe(false);
    expect(shouldAttemptUnpromptedStart(1_000 + UNPROMPTED_START_RETRY_MS - 1, 1_000)).toBe(false);
    expect(shouldAttemptUnpromptedStart(1_000 + UNPROMPTED_START_RETRY_MS, 1_000)).toBe(true);
  });
});
