// Gate for the activation greeting (HUD-STATE.md H-D4).
//
// The greeting itself is model-generated through the normal Claude turn
// pipeline — nothing here composes words. This module only decides WHEN an
// activation earns one: the first summon is greeted, rapid re-activations go
// straight to listening so the shortcut never feels slower than the reel.

import { quietHoursGate } from "./quietHours";

export const GREETING_COOLDOWN_MS = 30 * 60 * 1000;
export const FULL_BRIEF_ABSENCE_MS = 8 * 60 * 60 * 1000;
const OPENING_RECEIPT_KEY = "eevee.opening-receipt.v1";
let fallbackOpeningReceipt: string | null = null;

export interface OpeningReceipt {
  lastGreetingAtMs: number | null;
  lastFullBriefAtMs: number | null;
  fullBriefDay: string | null;
  lastOvernightFinishedAtMs: number;
  monitorUpdates: Record<string, string>;
  pressingStories: string[];
}

const EMPTY_RECEIPT: OpeningReceipt = {
  lastGreetingAtMs: null,
  lastFullBriefAtMs: null,
  fullBriefDay: null,
  lastOvernightFinishedAtMs: 0,
  monitorUpdates: {},
  pressingStories: [],
};

function browserStorage(): Storage | null {
  try {
    return typeof window === "undefined" ? null : window.localStorage;
  } catch {
    return null;
  }
}

export function localDayKey(nowMs: number): string {
  const date = new Date(nowMs);
  return [
    date.getFullYear(),
    String(date.getMonth() + 1).padStart(2, "0"),
    String(date.getDate()).padStart(2, "0"),
  ].join("-");
}

export function readOpeningReceipt(): OpeningReceipt {
  const storage = browserStorage();
  try {
    const raw = storage?.getItem(OPENING_RECEIPT_KEY) ?? fallbackOpeningReceipt;
    const parsed = JSON.parse(raw ?? "null") as Partial<OpeningReceipt> | null;
    if (!parsed || typeof parsed !== "object") {
      return { ...EMPTY_RECEIPT, monitorUpdates: {}, pressingStories: [] };
    }
    return {
      lastGreetingAtMs: typeof parsed.lastGreetingAtMs === "number" ? parsed.lastGreetingAtMs : null,
      lastFullBriefAtMs: typeof parsed.lastFullBriefAtMs === "number" ? parsed.lastFullBriefAtMs : null,
      fullBriefDay: typeof parsed.fullBriefDay === "string" ? parsed.fullBriefDay : null,
      lastOvernightFinishedAtMs: typeof parsed.lastOvernightFinishedAtMs === "number"
        ? parsed.lastOvernightFinishedAtMs
        : 0,
      monitorUpdates: parsed.monitorUpdates && typeof parsed.monitorUpdates === "object"
        ? parsed.monitorUpdates
        : {},
      pressingStories: Array.isArray(parsed.pressingStories)
        ? parsed.pressingStories.filter((story): story is string => typeof story === "string").slice(-50)
        : [],
    };
  } catch {
    return { ...EMPTY_RECEIPT, monitorUpdates: {}, pressingStories: [] };
  }
}

export function writeOpeningReceipt(receipt: OpeningReceipt): void {
  const raw = JSON.stringify(receipt);
  try {
    const storage = browserStorage();
    if (storage) storage.setItem(OPENING_RECEIPT_KEY, raw);
    else fallbackOpeningReceipt = raw;
  } catch {
    fallbackOpeningReceipt = raw;
  }
}

/** Record only the monitor lines whose playback actually completed. */
export function acknowledgeOpeningMonitors(
  monitors: readonly { name: string; update: string }[],
): void {
  const receipt = readOpeningReceipt();
  const monitorUpdates = { ...receipt.monitorUpdates };
  for (const monitor of monitors) {
    monitorUpdates[monitor.name] = monitor.update;
  }
  writeOpeningReceipt({ ...receipt, monitorUpdates });
}

/** Advance the overnight cursor only after its spoken summary completes. */
export function acknowledgeOpeningJobs(
  jobs: readonly { finished_at_unix_ms?: number }[],
): void {
  const receipt = readOpeningReceipt();
  writeOpeningReceipt({
    ...receipt,
    lastOvernightFinishedAtMs: Math.max(
      receipt.lastOvernightFinishedAtMs,
      ...jobs.map((job) => job.finished_at_unix_ms ?? 0),
    ),
  });
}

/** Retire only pressing stories that were really spoken. */
export function acknowledgeOpeningStories(stories: readonly string[]): void {
  const receipt = readOpeningReceipt();
  writeOpeningReceipt({
    ...receipt,
    pressingStories: [...new Set([
      ...receipt.pressingStories,
      ...stories,
    ])].slice(-50),
  });
}

/** A full brief is delivered only when the last audible beat completes. */
export function acknowledgeFullOpeningBrief(nowMs: number): void {
  writeOpeningReceipt({
    ...readOpeningReceipt(),
    lastFullBriefAtMs: nowMs,
    fullBriefDay: localDayKey(nowMs),
  });
}

export function shouldDeliverFullBrief(
  nowMs: number,
  receipt: OpeningReceipt,
  longAbsenceMs: number = FULL_BRIEF_ABSENCE_MS,
): boolean {
  if (receipt.fullBriefDay !== localDayKey(nowMs)) return true;
  return receipt.lastFullBriefAtMs === null
    || nowMs - receipt.lastFullBriefAtMs >= longAbsenceMs;
}

export function changedOpeningMonitors<T extends { name: string; update: string }>(
  monitors: readonly T[],
  receipt: OpeningReceipt,
  includeAll: boolean,
): T[] {
  return includeAll
    ? [...monitors]
    : monitors.filter(
      (monitor) => receipt.monitorUpdates[monitor.name] !== monitor.update,
    );
}

export function unseenOpeningJobs<T extends { finished_at_unix_ms?: number }>(
  jobs: readonly T[],
  receipt: OpeningReceipt,
): T[] {
  return jobs.filter(
    (job) => (job.finished_at_unix_ms ?? 0) > receipt.lastOvernightFinishedAtMs,
  );
}

export function unseenPressingStories(
  stories: readonly string[],
  receipt: OpeningReceipt,
): string[] {
  return stories.filter((story) => !receipt.pressingStories.includes(story));
}

export function shouldGreetOnActivation(
  nowMs: number,
  lastGreetingAtMs: number | null,
  cooldownMs: number = GREETING_COOLDOWN_MS,
): boolean {
  if (lastGreetingAtMs === null) return true;
  return nowMs - lastGreetingAtMs >= cooldownMs;
}

/**
 * Process-wide gate instance. Module state on purpose: the hook can remount
 * (StrictMode, view switches) and a remount must not re-greet the owner.
 */
export const activationGreetingGate = {
  lastGreetingAtMs: null as number | null,
  shouldGreet(nowMs: number): boolean {
    const persisted = readOpeningReceipt().lastGreetingAtMs;
    const last = persisted === null
      ? this.lastGreetingAtMs
      : Math.max(this.lastGreetingAtMs ?? persisted, persisted);
    return shouldGreetOnActivation(nowMs, last);
  },
  markGreeted(nowMs: number): void {
    this.lastGreetingAtMs = nowMs;
    writeOpeningReceipt({ ...readOpeningReceipt(), lastGreetingAtMs: nowMs });
  },
  reset(): void {
    this.lastGreetingAtMs = null;
    fallbackOpeningReceipt = null;
    try {
      browserStorage()?.removeItem(OPENING_RECEIPT_KEY);
    } catch {
      // Test and private-storage reset remains best effort.
    }
  },
};

/**
 * The gate the shortcut actually uses: cooldown AND night silence (C-D8).
 *
 * Composed rather than folded into `shouldGreetOnActivation`, because the two
 * refusals answer different questions — the cooldown is about pace, the quiet
 * period is about consent. A man who summons Eevee at 2am has come for one
 * specific thing, and the greeting is both the part he did not ask for and the
 * part that carries across a dark room.
 *
 * `markGreeted` still delegates, so a suppressed greeting leaves the cooldown
 * untouched: the first greeting he actually hears is a real first greeting.
 */
export const quietAwareActivationGreetingGate = {
  shouldGreet(nowMs: number): boolean {
    return (
      quietHoursGate.mayInterrupt(new Date(nowMs))
      && activationGreetingGate.shouldGreet(nowMs)
    );
  },
  markGreeted(nowMs: number): void {
    activationGreetingGate.markGreeted(nowMs);
  },
};
