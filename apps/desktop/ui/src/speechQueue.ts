/**
 * One voice line at a time, in order, finishing before the next begins.
 *
 * # Why a queue and not the floor it replaces
 *
 * `speechFloor` let one speaker hold a claim and DROPPED anyone who arrived
 * while it was held. Two things went wrong with that, and the owner hit both:
 *
 * 1. **It still overlapped.** The claim expired after twenty seconds whether or
 *    not she had stopped talking, so a long opening — the overnight rundown is
 *    exactly that — let the next speaker barge straight into the middle of it.
 * 2. **It lost what he wanted to hear.** A line that could not get the floor
 *    was thrown away. Open the app and the greeting wins; the rundown he
 *    actually cared about is discarded, silently, forever.
 *
 * His instruction, after being made to debug it more than once:
 *
 * > "Just tell me one voiceline at a time. 'Hey Boss, (add a little greeting)'
 * > 'Here's your rundown for what happened overnight' then she tells me what
 * > she took care of and make suggestions for the day."
 *
 * That is a sequence, not a contest. So lines queue and are spoken in order,
 * and the next one is only released when the previous has actually finished —
 * not when a timer says it probably has.
 *
 * # What still gets dropped, and why
 *
 * Queueing everything forever would be its own bug: a nudge about standing up,
 * delivered four minutes late behind a rundown, is noise. So an entry may carry
 * a freshness limit, and anything past it is discarded when its turn comes
 * rather than spoken stale. Entries of the same kind collapse — two "you have
 * been at this a while" lines are one fact, not two.
 *
 * # Ordering
 *
 * Insertion order, except that a line he explicitly asked for outranks one
 * Eevee thought of herself. He is waiting for the first; the second can wait
 * for him.
 */

import type { SpeechClaimant } from "./speechFloor";

/** How long a queued line may wait before it is no longer worth saying. */
export const DEFAULT_FRESHNESS_MS = 5 * 60_000;

/**
 * Longest a single line may hold the queue before the next is released.
 *
 * A backstop, not a schedule. Speech normally ends with an explicit
 * `finished()`; this only matters when that signal never arrives — a dropped
 * socket, a model that stalls mid-sentence — and without it one lost callback
 * would silence her permanently. Ninety seconds is longer than any line she
 * should ever produce.
 */
export const STUCK_AFTER_MS = 90_000;

/** Lines he asked for outrank lines Eevee thought of by herself. */
const REQUESTED: readonly SpeechClaimant[] = [
  "requested",
  "reminder",
  "deputy",
  // The next step in a walkthrough is still an answer to work he asked for.
  "screen-followup",
  "greeting",
  // The walked schedule is part of the opening he dictated, not a line she
  // thought of — it ranks with the run it belongs to.
  "schedule",
  "night-summary",
  // Likewise the closing recommendation: he asked for it by example, so it
  // outranks anything she merely thought of.
  "recommendation",
];

export interface SpeechRequest {
  kind: SpeechClaimant;
  /**
   * The durable opening category this planned line delivers.
   *
   * Kept on the request all the way through the queue so the caller can
   * acknowledge the category only after this line's audio has finished.
   */
  openingReceiptPart?:
    | "greeting"
    | "monitors"
    | "overnight"
    | "schedule"
    | "pressing"
    // Derived from the beats above rather than from material of its own, so
    // there is nothing for the receipt to dedupe on: it is present exactly
    // when the opening carried something, and absent otherwise.
    | "recommendation";
  /**
   * Position in a planned run, when this line is part of one.
   *
   * The opening is a SEQUENCE — greeting, then the overnight rundown, then what
   * she handled, then suggestions — and the owner dictated that order
   * explicitly. Without this it was fed through the priority sort below, which
   * ranks "lines he asked for" above "lines she thought of"; `work-noticed` is
   * not on that list and `requested` is, so his order came out inverted and he
   * heard the suggestions for the day BEFORE what she had taken care of.
   *
   * Anything carrying a sequence keeps its place relative to the rest of its
   * run, and the run stays ahead of spontaneous lines. Absent for everything
   * that is not part of a plan, which is almost everything.
   */
  sequence?: number;
  /**
   * Run after this line's audio finishes, not when it is queued or submitted.
   *
   * The reminder path needs it and had nothing like it. It called
   * `acknowledge_reminder` the moment `speakUnprompted` returned — and
   * `speakUnprompted` now always returns true, because the queue that replaced
   * the old dropping floor accepts everything. So a reminder was recorded as
   * delivered while it was still sitting in a JS array behind whatever Eevee
   * was mid-sentence on, and if the window reloaded or the mic was stopped
   * before its turn came, `next_due` would never return it again.
   *
   * That is the one failure the Rust side's own comment says a reminder cannot
   * have: "it stays outstanding, this tick re-offers it a minute later".
   */
  onSpoken?: () => void;
  /**
   * This cannot wait behind what she is already saying.
   *
   * # Why the queue needed a way to be cut
   *
   * Everything here is polite: a new line waits for the one in flight, and
   * `rank` only decides which polite line goes next. That is right for almost
   * everything, and it is exactly wrong for the case the owner asked for —
   * "she should interrupt me". A line that changes where he is heading is worth
   * less the longer it waits behind a remark about the news, and by the time
   * her sentence finishes he has usually moved on.
   *
   * An urgent line goes to the front AND stops the one already being spoken.
   * Whether a thing is urgent is her judgment, not a property of its kind —
   * `eevee.owner.interject` is how she says so, and nothing sets this from a
   * hardcoded list of kinds, deliberately.
   */
  urgent?: boolean;
  /** What to say, or the instruction that produces it. */
  brief: string;
  /**
   * Discard rather than speak if it has waited longer than this.
   *
   * Omit for lines that stay true however long they wait — a finished job, a
   * reminder he set. Set it for observations that go stale.
   */
  freshnessMs?: number;
  /**
   * What this line is ABOUT, when the same thing can be offered twice.
   *
   * Distinct from `collapses`, which is about two observations of one
   * continuing state. This is one event offered repeatedly by a producer that
   * cannot know it is already queued.
   *
   * The reminder tick is exactly that. It deliberately does not retire a
   * reminder when it emits it — "it stays outstanding, this tick re-offers it a
   * minute later, and `acknowledge_reminder` is what retires it" — and
   * acknowledgement now happens when the line is SPOKEN. So while one waits
   * behind the opening rundown, the tick appends another copy of the same
   * reminder every sixty seconds, and he hears "he asked to be reminded: leave
   * for the airport" once per minute of backlog. Reminders cannot collapse (two
   * different reminders are two things that both happened), so the only thing
   * that can tell these apart is the reminder's own id.
   */
  identity?: string;
  /**
   * When this line first joined the queue, if it has been here before.
   *
   * Set only by `next()`, and honoured by `enqueue`, so a line PUT BACK after a
   * failed send keeps its original age. Without it, the drain's retry path
   * re-enqueued with a fresh `Date.now()` and `freshnessMs` measured time since
   * the last failed attempt rather than time since the observation — so a nudge
   * about how long he had been sitting could be said an hour after it was true,
   * as long as the socket had kept failing.
   */
  queuedAt?: number;
}

interface Queued extends SpeechRequest {
  queuedAt: number;
  /** Arrival order, so the sort never depends on the engine's stability. */
  arrivedAt: number;
}

export interface SpeechQueue {
  /**
   * Add a line. Returns false when it was collapsed into one already waiting.
   *
   * Never returns false because the queue was busy — that is the whole point.
   */
  enqueue(request: SpeechRequest, now: number): boolean;
  /**
   * The next line to speak, or null when nothing is due.
   *
   * Returns null while a line is still being spoken. Calling it repeatedly is
   * safe and is how a caller polls.
   */
  next(now: number): SpeechRequest | null;
  /** The line that was being spoken has finished. */
  finished(): void;
  /** True while a line is in flight. */
  speaking(): boolean;
  /**
   * Is something waiting that should cut off what is being said right now?
   *
   * Asked by the drain rather than acted on here, because stopping audio is the
   * voice session's business and this module deliberately knows nothing about
   * it.
   */
  wantsToCutIn(): boolean;
  /** How many are waiting. */
  waiting(): number;
  /** Keep a spoken event deduplicated until its durable acknowledgement lands. */
  retainIdentity(identity: string): void;
  /** Release a retained event only after its acknowledgement succeeds. */
  releaseIdentity(identity: string): void;
  /** Forget everything, e.g. when he interrupts. */
  clear(): void;
}

export function createSpeechQueue(stuckAfterMs: number = STUCK_AFTER_MS): SpeechQueue {
  let queue: Queued[] = [];
  let inFlight: {
    kind: SpeechClaimant;
    identity?: string;
    startedAt: number;
  } | null = null;
  const retainedIdentities = new Set<string>();

  const rank = (kind: SpeechClaimant) => (REQUESTED.includes(kind) ? 0 : 1);
  /**
   * Kinds where a second line genuinely replaces the first.
   *
   * Observations about a continuing state: "you have been at this a while" said
   * twice is one fact, and the newer one is measured from more recent state.
   *
   * Everything NOT on this list is an EVENT — a reminder coming due, a job
   * finishing — and two of those are two things that both happened. Collapsing
   * them destroyed the second: the runtime marks a reminder delivered the
   * moment it hands it over, so a reminder silently replaced here is a reminder
   * he set, was charged for, and never heard.
   */
  const collapses = (kind: SpeechClaimant) =>
    kind === "care-nudge"
    || kind === "work-noticed"
    || kind === "owner-returned"
    || kind === "screen-followup";
  /** Monotonic, so the sort below is stable without depending on Array.sort. */
  let arrived = 0;

  return {
    enqueue(request, now) {
      // Already waiting or being spoken, and it is the same one. Not a second
      // event — the same event offered again by a producer that cannot see the
      // queue.
      if (
        request.identity !== undefined
        && (
          inFlight?.identity === request.identity
          || queue.some((entry) => entry.identity === request.identity)
          || retainedIdentities.has(request.identity)
        )
      ) {
        return false;
      }
      // Two observations of the same continuing state are one fact said twice,
      // and the newer brief wins. Two EVENTS of the same kind are two things
      // that both happened, and both have to be said — see `collapses`.
      if (collapses(request.kind)) {
        // A PLANNED beat is never collapsed into.
        //
        // The opening's third beat — what she took care of — carries
        // `kind: "work-noticed"` and `sequence: 2`, the same kind as the
        // spontaneous work notice. Without this exclusion, a work notice
        // arriving while the opening is still queued replaces that beat
        // wholesale, keeping its arrival order but taking its brief: he asks
        // for his rundown and hears a remark about a build where "here is what
        // I took care of" should have been.
        //
        // Collapsing is about two observations of one continuing state. A beat
        // in a run he asked for is neither.
        const existing = queue.findIndex(
          (entry) => entry.kind === request.kind && entry.sequence === undefined,
        );
        if (existing !== -1) {
          queue[existing] = { ...request, queuedAt: now, arrivedAt: queue[existing].arrivedAt };
          return false;
        }
      }
      arrived += 1;
      queue.push({
        ...request,
        // Its original age when it is being put back; now when it is new.
        queuedAt: request.queuedAt ?? now,
        arrivedAt: arrived,
      });
      // A planned run keeps its own order and stays ahead of anything
      // spontaneous; everything else falls back to "what he asked for first",
      // then to arrival. Sorting on an explicit counter rather than relying on
      // sort stability, because the property being protected is the order the
      // owner dictated out loud.
      queue.sort((a, b) => {
        const planned = (entry: Queued) => (entry.sequence === undefined ? 1 : 0);
        const urgent = (entry: Queued) => (entry.urgent === true ? 0 : 1);
        return (
          // Ahead of a planned run too. A run is an order he gave; an urgent
          // line is a reason that order may no longer be the right one.
          urgent(a) - urgent(b)
          || planned(a) - planned(b)
          || (a.sequence ?? 0) - (b.sequence ?? 0)
          || rank(a.kind) - rank(b.kind)
          || a.arrivedAt - b.arrivedAt
        );
      });
      return true;
    },

    next(now) {
      if (inFlight) {
        // The backstop. Only reachable when `finished()` never arrived, which
        // means something upstream broke — better a late line than silence
        // forever.
        if (now - inFlight.startedAt < stuckAfterMs) return null;
        inFlight = null;
      }

      while (queue.length > 0) {
        const entry = queue.shift()!;
        const limit = entry.freshnessMs;
        if (limit !== undefined && now - entry.queuedAt > limit) {
          // Its moment passed while it waited. Said now it is noise.
          continue;
        }
        inFlight = {
          kind: entry.kind,
          identity: entry.identity,
          startedAt: now,
        };
        // Every field of `SpeechRequest`, named explicitly and typed as one.
        //
        // This is rebuilt rather than passed through because `Queued` carries
        // two private bookkeeping fields. It has been the source of two bugs
        // already — `sequence` and then `onSpoken` were each added to the
        // request and silently dropped here, and a dropped `onSpoken` means a
        // reminder is never retired at all.
        //
        // The annotation is what stops a third: `SpeechRequest` gaining a
        // required field makes this line fail to compile.
        const request: SpeechRequest = {
          kind: entry.kind,
          brief: entry.brief,
          freshnessMs: entry.freshnessMs,
          sequence: entry.sequence,
          onSpoken: entry.onSpoken,
          identity: entry.identity,
          urgent: entry.urgent,
          openingReceiptPart: entry.openingReceiptPart,
          // Carried out so a caller that puts it back does not reset its age.
          queuedAt: entry.queuedAt,
        };
        return request;
      }
      return null;
    },

    finished() {
      inFlight = null;
    },

    wantsToCutIn() {
      return inFlight !== null && queue.some((entry) => entry.urgent === true);
    },

    speaking() {
      return inFlight !== null;
    },

    waiting() {
      return queue.length;
    },

    retainIdentity(identity) {
      retainedIdentities.add(identity);
    },

    releaseIdentity(identity) {
      retainedIdentities.delete(identity);
    },

    clear() {
      queue = [];
      inFlight = null;
    },
  };
}
