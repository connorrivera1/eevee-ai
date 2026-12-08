/**
 * Saying one thing without being asked.
 *
 * # What the owner asked for
 *
 * > "I just don't like how she's nothing without me. Like she can't do a single
 * > thing unprompted. I want her to be autonomous, literally like Jarvis is to
 * > Tony."
 *
 * The decision itself was built weeks ago and has never run. `decide_nudge`
 * weighs the signals, refuses inside quiet hours, refuses until he has engaged,
 * refuses an occasion it has already stated, and enforces a minimum spacing —
 * all of it unit-tested, and all of it reachable only if the model thought to
 * call a tool. The `care_nudge` table has no rows. This is the other end of the
 * wire: the runtime now asks every minute, and this decides how the answer
 * reaches him.
 *
 * # Why the sentence is not simply spoken
 *
 * Two things must not happen, and the obvious implementation does both.
 *
 * Speaking through `narrateBriefing` calls `realtimeVoice.stop()`, which tears
 * down the live socket. A nudge that arrived mid-conversation would therefore
 * kill the conversation it interrupted — the worst possible behaviour for a
 * feature whose entire justification is that she is *present*.
 *
 * And a nudge delivered while he is already talking to her is not a nudge, it
 * is an interruption. The whole value of an unprompted line is its timing, so a
 * nudge that cannot be said well is dropped rather than queued: it describes
 * this minute, and a minute later it is a stale remark about a stretch of work
 * that has already ended.
 */

/** Where the nudge can go, in the order it is preferred. */
export type NudgeDelivery =
  | { kind: "speak"; brief: string }
  | { kind: "dropped"; reason: "busy" | "no-voice" };

export interface NudgeContext {
  /** A realtime session is open and idle — she can simply say it. */
  voiceOpen: boolean;
  /** She is mid-reply, or he is mid-sentence. */
  busy: boolean;
}

/**
 * Turn the runtime's sentence into an instruction for the speaking model.
 *
 * The runtime's `sentence` is the *floor*, not the script: it names the
 * measurement Eevee is permitted to state, and nothing more. Handing it to the
 * model as a brief keeps the figure honest — the guard downstream still checks
 * it — while letting the line come out in her register rather than as a
 * generated status string, which is what the owner has complained about twice.
 */
export function deliverNudge(sentence: string, context: NudgeContext): NudgeDelivery {
  const trimmed = sentence.trim();
  if (!trimmed) return { kind: "dropped", reason: "no-voice" };
  if (!context.voiceOpen) return { kind: "dropped", reason: "no-voice" };
  // `busy` no longer drops it.
  //
  // Mid-turn is still the wrong moment to SAY it — but dropping it was the
  // wrong remedy once the speech queue replaced the old dropping floor. The
  // queue already waits for her to finish, and it already discards a line whose
  // moment has passed rather than saying it stale.
  //
  // Dropping here threw away an occasion the RUST side had already claimed:
  // `care_nudge_now` marks it spent when it evaluates, so a nudge discarded for
  // being busy was never re-offered. The observation was made, recorded as
  // delivered, and never said.
  //
  // The caller queues it with a freshness limit; see `NUDGE_FRESHNESS_MS`.
  return {
    kind: "speak",
    brief:
      "Unprompted \u2014 he did not ask, you noticed. Say what you make of it, "
      + "not what it is: he can read a clock, and the only thing he cannot get "
      + "anywhere else is your read on it.\n"
      + "Dry, blunt, amused, or plainly on his side \u2014 whichever this "
      + "actually deserves. If it deserves nothing, it was not worth saying and "
      + "you say nothing.\n"
      + "Two short sentences at most. No question, no offer to do something "
      + "about it, no follow-up.\n"
      + "The figure below is the only number you have. Say it exactly as written "
      + "or leave it out entirely \u2014 do not round it, do not soften it into "
      + "a range, do not reach for a second one.\n"
      + "Do not phrase this the way you phrased the last unprompted thing you "
      + "said to him.\n"
      + `What you noticed: ${trimmed}`,
  };
}

/**
 * How long a queued nudge stays worth saying.
 *
 * Four minutes. These are observations about a continuing state — how long he
 * has been sitting, how long since he ate — so one delivered behind a long
 * answer is still true, and one delivered ten minutes later is about a moment
 * that has passed.
 */
export const NUDGE_FRESHNESS_MS = 4 * 60_000;
