// Night silence, and the morning debt it creates.
//
// The owner's rule, in his words: silent from 12:00am to 8:00am, and "I will
// not be briefed on everything until she sees I have opened the app again."
// Those are two separate mechanisms and conflating them is the classic way to
// get this wrong:
//
//   * The WINDOW is a clock fact. Midnight to eight, local time.
//   * The HOLD is a consent fact. Eight in the morning is when the *timer*
//     stops, not when Eevee starts talking. She keeps her mouth shut until
//     the owner shows up, whether that is 8:01 or the following Tuesday.
//
// So the quiet period is `window OR not-yet-acknowledged`, and only an
// explicit act of opening the app clears it.
//
// What this module does NOT gate: replies to the owner. If he wakes at 2am and
// asks a question, he gets an answer — "wait for my direction when I wake up"
// is an instruction about unprompted speech, not a vow of silence. Only
// proactive output passes through here.
//
// See docs/handoff/CONVERSATION-STATE.md C-D8.

/** Local-clock hour when silence begins. */
export const QUIET_START_HOUR = 0;
/** Local-clock hour when the hard timer releases — NOT when speech resumes. */
export const QUIET_END_HOUR = 8;

export interface QuietWindow {
  startHour: number;
  endHour: number;
}

export const DEFAULT_QUIET_WINDOW: QuietWindow = {
  startHour: QUIET_START_HOUR,
  endHour: QUIET_END_HOUR,
};

export type QuietPhase =
  /** Inside the hard window. Nothing unprompted, at all. */
  | "silent"
  /** Past the window, but the owner has not opened the app since it began. */
  | "holding"
  /** Normal operation. */
  | "off";

/**
 * How badly something wants to be heard.
 *
 * `life_safety` is deliberately the only thing that can break the window, and
 * it is deliberately not called "urgent" or "critical" — those words attract
 * callers. A failing deploy is critical. A production outage is urgent. Both
 * wait until morning. This level is for sensors that indicate the owner may
 * come to physical harm while asleep, and the allow-list below is the whole
 * definition; nothing else may raise itself to it.
 */
export type QuietSeverity = "routine" | "life_safety";

/**
 * The complete break-glass list.
 *
 * Kept as data, and kept short, so that "what can wake me at 3am" is a
 * question with a readable answer rather than an emergent property of a
 * hundred call sites. Adding to this list should feel like a decision.
 */
export const LIFE_SAFETY_SOURCES: readonly string[] = [
  "smoke_detector",
  "carbon_monoxide_detector",
  "gas_leak_detector",
  "water_leak_shutoff",
  "intrusion_confirmed",
  "personal_medical_alert",
];

export function isLifeSafetySource(source: string): boolean {
  return LIFE_SAFETY_SOURCES.includes(source.trim().toLowerCase());
}

/**
 * How long a sensor must be *continuously* alarming before it counts.
 *
 * Being on the allow-list is not enough to wake the owner. Nuisance trips are
 * the normal behaviour of these devices, not the exception — steam and toast
 * set off smoke alarms, a passing cat trips a motion sensor — and a system that
 * treats the first frame of a signal as truth will wake him for all of them and
 * be ignored within a week. The dwell is what separates "a sensor twitched"
 * from "something is happening".
 *
 * The numbers are per-source because the failure modes differ, not for
 * symmetry:
 *   * smoke — the most nuisance-prone of the set; cooking and shower steam
 *     both clear well inside thirty seconds.
 *   * carbon monoxide / gas — colourless and quick to incapacitate, so the
 *     dwell buys only enough time to reject a single spurious reading.
 *   * water — genuinely damaging but not a threat to a sleeping person, so it
 *     can afford to be sure.
 *   * intrusion — a single trip is meaningless; this one is never satisfied by
 *     dwell alone and always demands a second sensor (see below).
 *   * medical alert — a person deliberately pressed a button. The press IS the
 *     confirmation, and adding delay to it would be indefensible.
 */
export const LIFE_SAFETY_DWELL_MS: Readonly<Record<string, number>> = {
  smoke_detector: 30_000,
  carbon_monoxide_detector: 20_000,
  gas_leak_detector: 20_000,
  water_leak_shutoff: 60_000,
  intrusion_confirmed: Number.POSITIVE_INFINITY,
  personal_medical_alert: 0,
};

/**
 * Minimum dwell even when a second sensor agrees.
 *
 * Corroboration lowers the bar; it must not remove it. Interconnected smoke
 * alarms are the normal residential install and are mandated in much of the
 * US — when one sounds they ALL sound, simultaneously, by design. So the very
 * first evaluation of a burnt-toast alarm arrives as `sustained_ms: 0` with
 * five corroborators, and a bare `corroborating_sources > 0` check would hand
 * that a full-volume 3am interrupt zero milliseconds after the first chirp,
 * bypassing the thirty-second smoke dwell entirely in the single most common
 * deployment. Short, because a genuinely fast event tripping several distinct
 * sensors should not have to wait out a full solo dwell.
 */
export const CORROBORATED_DWELL_MS = 8_000;

export interface LifeSafetySignal {
  source: string;
  /** Continuous alarm duration as of evaluation. Resets when the alarm stops. */
  sustained_ms: number;
  /**
   * Count of other alarming allow-listed sources of a DIFFERENT kind.
   *
   * Different kind, not merely different device: six linked smoke detectors
   * reporting the same steam are one observation repeated, not six independent
   * ones, and counting them as corroboration is how a nuisance trip dresses
   * itself up as certainty.
   */
  corroborating_sources: number;
  /**
   * The alarm condition is genuinely over. This is the only field that
   * suppresses.
   */
  resolved: boolean;
  /**
   * A human pressed hush.
   *
   * Deliberately does NOT suppress. Hush on a UL 2034 CO alarm silences the
   * sounder for around ten minutes while gas is still present and still
   * rising; treating that as resolution means a half-asleep press blinds Eevee
   * for the rest of a real event and he goes back to sleep in a filling house.
   * Acknowledgement belongs to the announcement layer, which already dedupes by
   * item id — it must never reach the question of whether the danger is real.
   */
  acknowledged?: boolean;
}

/**
 * Decide whether a signal has earned the right to break the window.
 *
 * Two independent routes to confirmation, because either one alone has a
 * failure mode: dwell misses a fast-moving event that trips several sensors at
 * once, and corroboration misses a real fire that only one detector can see.
 *
 * Anything that fails both is not discarded — the caller records it, and the
 * owner reads about it in the morning. A false alarm he never heard is exactly
 * the outcome that makes the real one credible.
 */
export function isConfirmedLifeSafety(signal: LifeSafetySignal): boolean {
  const source = signal.source.trim().toLowerCase();
  if (!isLifeSafetySource(source)) return false;
  // Only genuine resolution suppresses. `acknowledged` is deliberately not
  // consulted here — see the field doc.
  if (signal.resolved) return false;
  if (!Number.isFinite(signal.sustained_ms)) return false;
  if (signal.corroborating_sources > 0) {
    // A distinct second sensor lowers the bar to a floor; it does not remove
    // it, or a house full of linked smoke alarms confirms itself instantly.
    return signal.sustained_ms >= CORROBORATED_DWELL_MS;
  }
  const dwell = LIFE_SAFETY_DWELL_MS[source] ?? Number.POSITIVE_INFINITY;
  // Infinity is the sentinel for "dwell can never satisfy this" — but
  // `Infinity >= Infinity` is true, so a signal arriving with a non-finite
  // sustained_ms (a saturating counter, a divide-by-zero rate, an undefined
  // coerced through arithmetic upstream) would self-confirm with no
  // corroboration and earn the right to wake him at 3am. That is precisely the
  // single-trip false alarm this table exists to reject, so the sentinel has to
  // be checked as a sentinel rather than compared as a number.
  if (!Number.isFinite(dwell)) return false;
  if (!Number.isFinite(signal.sustained_ms)) return false;
  return signal.sustained_ms >= dwell;
}

/**
 * The severity a signal is actually entitled to.
 *
 * Callers cannot hand `mayInterrupt` a "life_safety" label directly from a raw
 * event; they have to come through here. That is the point — it keeps the
 * decision to wake the owner in one auditable place rather than letting any
 * surface promote itself.
 *
 * # NOTHING CALLS THIS, AND THAT MATTERS MORE THAN USUAL
 *
 * There is no producer of a `LifeSafetySignal` anywhere in the app: no smoke
 * detector, no CO alarm, no Home Assistant sensor feed reaches this process. I
 * searched for one and there is none. Every `mayInterrupt` call site passes the
 * default severity, so today the quiet window is ABSOLUTE — nothing breaks it,
 * including a real alarm.
 *
 * That fails in the safe direction, and it is still worth writing down here in
 * capitals, because everything else in this file reads like a working
 * break-glass path: an allow-list, per-source dwell times, corroboration rules,
 * a considered decision that a hush press must not suppress. A person reading
 * it — including the owner, and including Eevee's own debugging specialist —
 * would reasonably conclude that a confirmed smoke alarm wakes him tonight.
 *
 * It does not. Wiring a sensor source is what would make it true; until then
 * this module decides correctly about signals that never arrive.
 */
export function classifyLifeSafety(signal: LifeSafetySignal): QuietSeverity {
  return isConfirmedLifeSafety(signal) ? "life_safety" : "routine";
}

/**
 * True when the local wall clock sits inside the window.
 *
 * Written against local getHours() rather than UTC arithmetic on purpose: the
 * owner's "midnight" is the one on his wall, and that is what changes under
 * daylight saving. On the spring-forward night 02:00 never occurs and on the
 * fall-back night it occurs twice; because this asks the clock rather than
 * counting elapsed milliseconds, both nights behave the way a person expects —
 * silence begins at the hour called midnight and ends at the hour called eight.
 */
export function isWithinQuietWindow(
  now: Date,
  window: QuietWindow = DEFAULT_QUIET_WINDOW,
): boolean {
  const hour = now.getHours();
  const { startHour, endHour } = window;
  // A window that wraps past midnight (e.g. 22 → 8) is a union, not a range.
  if (startHour > endHour) return hour >= startHour || hour < endHour;
  return hour >= startHour && hour < endHour;
}

/**
 * The instant the quiet period governing `now` began.
 *
 * This is the anchor that makes acknowledgement expire: an app opened at 10am
 * on Monday must not still count as "the owner has seen it" when Tuesday's
 * silence lifts. Comparing `lastOpenedAt` against this boundary is what resets
 * the hold every night without storing any per-night bookkeeping.
 */
export function quietPeriodStart(
  now: Date,
  window: QuietWindow = DEFAULT_QUIET_WINDOW,
): number {
  const start = new Date(now);
  start.setHours(window.startHour, 0, 0, 0);
  // Before today's start hour, the governing period is the one that opened
  // yesterday. Stepping the Date by date-of-month (rather than subtracting 24h)
  // keeps this correct across a DST boundary.
  if (start.getTime() > now.getTime()) start.setDate(start.getDate() - 1);
  return start.getTime();
}

export interface QuietPhaseInput {
  now: Date;
  /** When the owner last deliberately opened the app, or null if never. */
  lastOpenedAtMs: number | null;
  window?: QuietWindow;
}

/**
 * The instant the quiet period governing `now` released its hard timer.
 *
 * This — not `quietPeriodStart` — is what an acknowledgement must beat, and the
 * difference is the whole feature. Anchoring the hold to the window's START
 * means a 00:20 question satisfies that same night's hold: the owner asks one
 * thing before bed, and at 08:00:00 sharp, with no further act from him, every
 * withheld surface releases at once and the overnight brief is narrated into a
 * dark bedroom. That is an alarm clock, and he asked for the opposite.
 *
 * Anchoring to the END instead means only an act performed *after* the silence
 * lifted can count as him showing up.
 */
export function quietPeriodEnd(
  now: Date,
  window: QuietWindow = DEFAULT_QUIET_WINDOW,
): number {
  const end = new Date(now);
  end.setHours(window.endHour, 0, 0, 0);
  // Before today's end hour the governing period is still yesterday's, whose
  // timer released this morning — except inside a wrapping window, where the
  // release belongs to the same calendar day the silence began.
  if (end.getTime() > now.getTime()) end.setDate(end.getDate() - 1);
  return end.getTime();
}

export function quietPhase(input: QuietPhaseInput): QuietPhase {
  const window = input.window ?? DEFAULT_QUIET_WINDOW;
  if (isWithinQuietWindow(input.now, window)) return "silent";
  const opened = input.lastOpenedAtMs;
  // Must post-date the release, not merely the onset. An in-window open is the
  // owner asking a question at 2am, which his rule explicitly says is not
  // consent to be briefed: "wait for my direction when I wake up."
  if (opened === null || opened < quietPeriodEnd(input.now, window)) return "holding";
  return "off";
}

/** True when unprompted output must be withheld and recorded instead. */
export function isQuiet(phase: QuietPhase): boolean {
  return phase !== "off";
}

/**
 * The single question every proactive surface asks before making noise.
 *
 * Responsive speech never calls this. If the owner asked, he gets an answer.
 */
export function mayInterrupt(
  phase: QuietPhase,
  severity: QuietSeverity = "routine",
): boolean {
  if (severity === "life_safety") return true;
  return !isQuiet(phase);
}

// ---------------------------------------------------------------------------
// Night watch — the room itself goes dark
// ---------------------------------------------------------------------------

/**
 * Owner, 2026-08-07, after seeing the boot splash render dark: "when Eevee
 * is in quiet hours, all the white turns to black, even the startup screen.
 * She stays muted and only responds in text unless I flip her switch off...
 * make her UI a black background instead of white during quiet hours, same
 * with the startup."
 *
 * Two effects, one clock:
 *
 *   * THEME — `body[data-night]` joins the dark-content scopes for exactly
 *     the quiet WINDOW. This is the clock fact only: at 8am the room
 *     brightens on its own, because a screen turning white in an empty room
 *     harms nobody, unlike speech.
 *   * VOICE — her REPLY voice, which `mayInterrupt` deliberately never
 *     gated ("if he wakes at 2am and asks a question, he gets an answer"),
 *     now goes text-only inside the window. The answer still arrives — in
 *     text. His switch is the exception, and it is scoped to the night he
 *     flips it in: tomorrow night starts muted again.
 */
export function isNightWatch(
  now: Date,
  window: QuietWindow = DEFAULT_QUIET_WINDOW,
): boolean {
  return isWithinQuietWindow(now, window);
}

/** Module state for the same remount reasons as `quietHoursGate`. */
export const nightWatch = {
  /** The quiet period the owner flipped the voice back on in, or null. */
  voiceOverrideForPeriodMs: null as number | null,

  /** Whether the room is dark right now. Pure clock; no override. */
  isDark(now: Date, window: QuietWindow = DEFAULT_QUIET_WINDOW): boolean {
    return isNightWatch(now, window);
  },

  /** Whether her reply voice is withheld right now. */
  voiceMuted(now: Date, window: QuietWindow = DEFAULT_QUIET_WINDOW): boolean {
    if (!isWithinQuietWindow(now, window)) return false;
    return this.voiceOverrideForPeriodMs !== quietPeriodStart(now, window);
  },

  /**
   * The owner flipped her switch. Toggles the override for THIS night and
   * returns the new muted state, so the control can label itself honestly.
   */
  flipVoice(now: Date, window: QuietWindow = DEFAULT_QUIET_WINDOW): boolean {
    const period = quietPeriodStart(now, window);
    this.voiceOverrideForPeriodMs =
      this.voiceOverrideForPeriodMs === period ? null : period;
    return this.voiceMuted(now, window);
  },

  reset(): void {
    this.voiceOverrideForPeriodMs = null;
  },
};

// ---------------------------------------------------------------------------
// The morning debt
// ---------------------------------------------------------------------------

export type NightDisposition =
  /** An agent dealt with it; the owner is being told, not asked. */
  | "handled"
  /** Needs a decision only the owner can make. */
  | "needs_owner"
  /** Neither — it simply happened. */
  | "informational";

export type NightTrust = "runtime_observed" | "untrusted_external";

export interface DeferredNightItem {
  id: string;
  at_unix_ms: number;
  /** One line, derived from a record that actually exists. */
  text: string;
  /** Where the claim came from, shown to the owner verbatim. */
  source: string;
  trust: NightTrust;
  disposition: NightDisposition;
}

/**
 * Bounded so a pathological overnight (a flapping service emitting every 15s)
 * cannot grow the queue without limit or bury the two things that mattered.
 */
export const MAX_DEFERRED_ITEMS = 120;

export interface NightLog {
  /** The quiet period these items belong to, for expiry. */
  period_start_unix_ms: number;
  items: DeferredNightItem[];
  /** Count of items suppressed after the cap, reported honestly in the brief. */
  dropped: number;
}

export function emptyNightLog(periodStartMs: number): NightLog {
  return { period_start_unix_ms: periodStartMs, items: [], dropped: 0 };
}

/**
 * Record something that would have been spoken.
 *
 * Returns a new log rather than mutating, so React state and the persistence
 * layer can share one representation without aliasing surprises.
 *
 * When the cap is reached, `needs_owner` items evict `informational` ones. The
 * alternative — dropping newest-first — would mean a night that starts with
 * noise can hide a 3am approval request behind a hundred headlines.
 */
export function recordDeferred(
  log: NightLog,
  item: DeferredNightItem,
): NightLog {
  if (log.items.some((existing) => existing.id === item.id)) return log;
  const items = [...log.items, item];
  if (items.length <= MAX_DEFERRED_ITEMS) {
    return { ...log, items };
  }
  const evictIndex = items.findIndex((candidate) => candidate.disposition === "informational");
  if (evictIndex === -1) {
    // Everything queued needs him. Drop the oldest and say so.
    return { ...log, items: items.slice(1), dropped: log.dropped + 1 };
  }
  items.splice(evictIndex, 1);
  return { ...log, items, dropped: log.dropped + 1 };
}

/** Discard a log that belongs to an earlier night. */
export function pruneNightLog(log: NightLog, periodStartMs: number): NightLog {
  return log.period_start_unix_ms === periodStartMs ? log : emptyNightLog(periodStartMs);
}

export interface NightSummary {
  /** False when nothing was withheld — the owner gets no morning speech. */
  reportable: boolean;
  handled: DeferredNightItem[];
  needs_owner: DeferredNightItem[];
  informational: DeferredNightItem[];
  dropped: number;
  /** Honest single line; states quiet plainly rather than inventing filler. */
  headline: string;
}

function plural(count: number, one: string, many: string): string {
  return `${count} ${count === 1 ? one : many}`;
}

/**
 * Assemble what she says when he finally opens the app.
 *
 * Ordering follows the register rules: the thing that needs him leads, because
 * a summary whose first sentence is a headline he does not care about is a
 * summary he stops listening to.
 */
export function summarizeNight(log: NightLog): NightSummary {
  const handled = log.items.filter((item) => item.disposition === "handled");
  const needsOwner = log.items.filter((item) => item.disposition === "needs_owner");
  const informational = log.items.filter((item) => item.disposition === "informational");

  if (log.items.length === 0) {
    return {
      reportable: false,
      handled,
      needs_owner: needsOwner,
      informational,
      dropped: log.dropped,
      headline: "Nothing overnight.",
    };
  }

  const parts: string[] = [];
  if (needsOwner.length > 0) {
    parts.push(`${plural(needsOwner.length, "thing needs", "things need")} you`);
  }
  if (handled.length > 0) {
    parts.push(`${plural(handled.length, "was", "were")} handled`);
  }
  if (informational.length > 0 && parts.length === 0) {
    parts.push(plural(informational.length, "item", "items"));
  }

  return {
    reportable: true,
    handled,
    needs_owner: needsOwner,
    informational,
    dropped: log.dropped,
    headline: parts.join(", ") + ".",
  };
}

// ---------------------------------------------------------------------------
// Process-wide gate
// ---------------------------------------------------------------------------

/**
 * Module state, for the same reason `activationGreetingGate` is module state:
 * the hook remounts under StrictMode and on view switches, and a remount must
 * not reopen the night or re-deliver a summary the owner already heard.
 */
export const quietHoursGate = {
  lastOpenedAtMs: null as number | null,
  summaryDeliveredForPeriodMs: null as number | null,
  /** Set while a summary is being spoken, so the clock cannot start a second. */
  inFlightPeriodMs: null as number | null,
  log: emptyNightLog(0),

  phase(now: Date, window: QuietWindow = DEFAULT_QUIET_WINDOW): QuietPhase {
    return quietPhase({ now, lastOpenedAtMs: this.lastOpenedAtMs, window });
  },

  mayInterrupt(
    now: Date,
    severity: QuietSeverity = "routine",
    window: QuietWindow = DEFAULT_QUIET_WINDOW,
  ): boolean {
    return mayInterrupt(this.phase(now, window), severity);
  },

  /** Record something withheld. Call only when `mayInterrupt` said no. */
  defer(now: Date, item: DeferredNightItem, window: QuietWindow = DEFAULT_QUIET_WINDOW): void {
    const periodStart = quietPeriodStart(now, window);
    this.log = recordDeferred(pruneNightLog(this.log, periodStart), item);
  },

  /**
   * The owner deliberately opened the app.
   *
   * Only explicit intent belongs here — the activation shortcut, a click on the
   * sleep face, a Dock reopen. Not window focus, and emphatically not "a view
   * other than the sleep face is on screen", which is true of a machine left
   * running in an empty room all night.
   */
  markOpened(nowMs: number): void {
    this.lastOpenedAtMs = nowMs;
  },

  /**
   * Claim the overnight summary, exactly once per quiet period.
   *
   * Returns null when there is nothing to say or it has already been said, so
   * the caller can treat "no summary" and "already delivered" identically.
   */
  /**
   * Offer the overnight summary without destroying it.
   *
   * Delivery is a two-step handshake — `peek` then `commit` — and the reason is
   * that speech can fail long after the decision to speak. The narration path
   * rejects when the realtime session is not yet constructed (a cold start
   * where the sleep face is clickable before the bridge resolves), when the
   * ElevenLabs token request fails, when there is no network at the moment he
   * wakes, or when a busy night's segments exceed the assistant-text cap. A
   * claim that cleared the log up front turned every one of those into the
   * feature's worst outcome: the night silently erased, and the silence itself
   * reported as "nothing happened overnight" — with no way for him to know the
   * difference. Nothing is discarded until audio has actually been delivered.
   *
   * `inFlightPeriodMs` stops the 900ms interface clock from starting a second
   * narration while the first is still speaking.
   */
  peekSummary(now: Date, window: QuietWindow = DEFAULT_QUIET_WINDOW): NightSummary | null {
    const periodStart = quietPeriodStart(now, window);
    if (this.summaryDeliveredForPeriodMs === periodStart) return null;
    if (this.inFlightPeriodMs === periodStart) return null;
    if (this.phase(now, window) !== "off") return null;
    const summary = summarizeNight(pruneNightLog(this.log, periodStart));
    if (!summary.reportable) {
      // A quiet night still counts as delivered, so the clock stops asking.
      this.summaryDeliveredForPeriodMs = periodStart;
      return null;
    }
    this.inFlightPeriodMs = periodStart;
    return summary;
  },

  /**
   * The owner actually heard it. Now, and only now, discard the night.
   *
   * Completes the period `peekSummary` put in flight rather than re-deriving
   * one from the clock. Speech takes real time, and a brief that begins at
   * 23:59:59 finishes on the far side of midnight — re-deriving would stamp
   * delivery onto the night that has just begun, marking a summary as given
   * that was never assembled and swallowing the following morning's brief
   * entirely. The period a delivery belongs to is fixed when it is offered,
   * not when it happens to end.
   */
  commitSummary(now: Date, window: QuietWindow = DEFAULT_QUIET_WINDOW): void {
    const periodStart = this.inFlightPeriodMs ?? quietPeriodStart(now, window);
    this.summaryDeliveredForPeriodMs = periodStart;
    this.inFlightPeriodMs = null;
    this.log = emptyNightLog(periodStart);
  },

  /** Narration failed. Put the night back so the next tick can retry. */
  releaseSummary(): void {
    this.inFlightPeriodMs = null;
  },

  reset(): void {
    this.lastOpenedAtMs = null;
    this.summaryDeliveredForPeriodMs = null;
    this.inFlightPeriodMs = null;
    this.log = emptyNightLog(0);
  },
};
