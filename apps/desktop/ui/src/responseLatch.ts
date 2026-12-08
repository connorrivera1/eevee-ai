/**
 * The realtime response latch — the one thing standing between Eevee and
 * talking over herself.
 *
 * # The bug it exists to kill
 *
 * The realtime API allows exactly one open response at a time; a second
 * `response.create` against a live one is rejected with "conversation already
 * has an active response in progress". The socket used to raise its guard only
 * when the SERVER echoed `response.created` — a full round-trip after we asked.
 * In that window the guard read false, so a queued unprompted line sailed
 * through and fired a second request. Every wake did it, and the owner heard
 * it as her speaking over herself:
 *
 *     12:00:11  speaking greeting
 *     12:00:13  realtime said: "Hey Boss, good afternoon..."
 *     12:00:15  speaking work-noticed
 *     12:00:17  realtime error: Conversation already has an active response
 *
 * So the latch is raised when we ASK, not when we are told.
 *
 * # Why it is its own module
 *
 * Raising a latch optimistically means a latch that can stick. A stuck latch
 * does not make her overlap — it makes her SILENT, permanently, which is far
 * worse and much harder to notice. That risk is the whole reason this is a
 * separate, directly tested unit rather than three booleans inside a socket
 * closure that only an end-to-end run can exercise.
 *
 * Every exit is covered: the response finishing, the response failing, the
 * socket going away, and — because none of those three is guaranteed to
 * arrive — a watchdog that releases it regardless.
 */

/** Milliseconds before a response that never finished is assumed lost. */
export const RESPONSE_STUCK_AFTER_MS = 60_000;

export interface ResponseLatch {
  /** True while a response is open and a second one must not be requested. */
  readonly active: boolean;
  /**
   * Claim the latch. Returns false when one is already open, which is the
   * caller's signal to hold the line rather than drop it.
   */
  claim(nowMs: number): boolean;
  /**
   * Re-arm from the server's own `response.created`, without opening anything.
   * Never sends: this is the echo of our own request, so treating it as a new
   * claim would answer the echo with another request, forever.
   */
  confirm(nowMs: number): void;
  /** The response ended — completed, failed, cancelled, or socket closed. */
  release(): void;
  /**
   * Release if the response has been open impossibly long. Call from any
   * regular tick. Returns true when it actually broke a stuck latch, so the
   * caller can say so out loud — a latch that had to be broken is a defect
   * worth seeing in the log, not a silent recovery.
   */
  releaseIfStuck(nowMs: number): boolean;
}

export function createResponseLatch(
  stuckAfterMs: number = RESPONSE_STUCK_AFTER_MS,
): ResponseLatch {
  let active = false;
  let openedAt = 0;

  return {
    get active() {
      return active;
    },
    claim(nowMs) {
      if (active) return false;
      active = true;
      openedAt = nowMs;
      return true;
    },
    confirm(nowMs) {
      active = true;
      // Dated from the response actually starting rather than from when we
      // asked, so a slow round-trip does not eat into the watchdog's budget.
      openedAt = nowMs;
    },
    release() {
      active = false;
      openedAt = 0;
    },
    releaseIfStuck(nowMs) {
      if (!active) return false;
      if (nowMs - openedAt < stuckAfterMs) return false;
      active = false;
      openedAt = 0;
      return true;
    },
  };
}
