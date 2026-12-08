/**
 * One unprompted line at a time.
 *
 * # The bug this exists for
 *
 * The owner, twice:
 *
 * > "she's speaking over herself like three times everytime I open up the app"
 * > "she would like talk mid sentence, stop, then start again"
 *
 * Those are the same bug. Four things can speak without being asked — the
 * greeting, a care nudge, the owner-returned line, and a work-watch notice —
 * and on launch they all fire within the same tick. Each one guarded itself
 * with `phase === "speaking"`, which sounds right and is useless here: `phase`
 * does not become `speaking` until the model's first audio comes back, a whole
 * round trip after the turn was sent. Inside that window every guard reads
 * "not busy" and every line dispatches.
 *
 * The stop-and-restart is the same event heard from the other side. The
 * realtime session runs with `interrupt_response: true`, so each new turn
 * *cancels the one in flight*. Four turns racing means three cut-off sentences
 * and one survivor.
 *
 * # Why a claim rather than a queue
 *
 * The existing policy is to drop an unprompted line that cannot be said now,
 * not to hold it — "a remark about a build that broke twenty minutes ago is
 * history". That policy was right; only its busy-test was broken. So this is a
 * claim, taken *synchronously at dispatch*, before any await: whoever gets it
 * speaks, everyone else is dropped exactly as before.
 *
 * # Why it expires
 *
 * A claim released only by a completed turn is a claim that leaks the first
 * time a turn errors, and a leaked claim means Eevee goes permanently silent
 * on everything unprompted — a far worse failure than talking over herself. The
 * timeout is the backstop.
 */

/**
 * How long a claim survives without being released.
 *
 * Comfortably longer than a spoken line (two sentences is a few seconds) and
 * comfortably shorter than the owner noticing she has gone quiet.
 */
export const CLAIM_TIMEOUT_MS = 20_000;

/** What is holding the floor, for the log line when something is dropped. */
export type SpeechClaimant =
  | "greeting"
  /**
   * The day, walked block by block at the door.
   *
   * Part of the opening rather than a nudge: it queues behind the greeting
   * and the monitors, never preempts, and is dropped like any other beat if
   * he starts talking first — a schedule is the least perishable thing she
   * says all day.
   */
  | "schedule"
  /**
   * What to do first, and the question that hands him the floor.
   *
   * The last beat of the opening. Its own claimant rather than borrowing
   * `night-summary`: the tests that guard "skip the beat when nothing moved"
   * identify beats BY KIND, so a recommendation wearing the monitors' kind
   * made "nothing he watches moved" indistinguishable from "she had something
   * to recommend". Same rank as the rest of the opening, distinct identity.
   */
  | "recommendation"
  | "care-nudge"
  /**
   * Something she judged will not keep.
   *
   * The only claimant that PREEMPTS: it jumps the queue and stops the line
   * already being spoken. See `eevee.owner.interject` — the judgment that a
   * thing is urgent is hers, made per case, and nothing here infers it from a
   * kind. The owner asked for an assistant that interrupts him; this is it.
   */
  | "interjection"
  /**
   * A reminder he asked for out loud.
   *
   * Claims the floor without preempting: it will not cut across a sentence
   * already being spoken. It does not need to — the runtime re-offers an
   * undelivered reminder every minute until it is actually said, so losing the
   * floor costs a minute rather than the reminder.
   */
  | "reminder"
  /**
   * A background job she was given has finished.
   *
   * Ranks with the things he asked for rather than with her own ideas: he
   * commissioned the work, and an answer he never hears is the same as no
   * answer. Does not preempt — the tick re-offers, so a busy floor costs a
   * minute, not the result.
   */
  | "deputy"
  | "owner-returned"
  | "work-noticed"
  | "screen-followup"
  | "ambient-news"
  | "night-summary"
  | "requested";

export interface SpeechFloor {
  /**
   * Take the floor, or return false if someone already has it.
   *
   * `preempt` is for speech the owner actually asked for. A briefing he
   * requested must not be silently dropped because a care nudge happened to be
   * mid-sentence — his request outranks anything she volunteered. Everything
   * unprompted claims without it and is dropped when the floor is busy, which
   * is the existing policy: a remark about a build that broke twenty minutes
   * ago is history, not a queue entry.
   */
  claim(kind: SpeechClaimant, now: number, preempt?: boolean): boolean;
  /** Give it back. Safe to call when nothing is held. */
  release(): void;
  /** Who holds it, if anyone. Expired claims report as free. */
  heldBy(now: number): SpeechClaimant | null;
}

export function createSpeechFloor(timeout: number = CLAIM_TIMEOUT_MS): SpeechFloor {
  let holder: SpeechClaimant | null = null;
  let claimedAt = 0;

  const expired = (now: number) => holder !== null && now - claimedAt >= timeout;

  return {
    claim(kind, now, preempt = false) {
      if (holder !== null && !expired(now) && !preempt) return false;
      holder = kind;
      claimedAt = now;
      return true;
    },
    release() {
      holder = null;
      claimedAt = 0;
    },
    heldBy(now) {
      if (holder === null || expired(now)) return null;
      return holder;
    },
  };
}
