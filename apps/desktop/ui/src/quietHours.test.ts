import { beforeEach, describe, expect, it } from "vitest";
import {
  classifyLifeSafety,
  CORROBORATED_DWELL_MS,
  DEFAULT_QUIET_WINDOW,
  type DeferredNightItem,
  isConfirmedLifeSafety,
  isLifeSafetySource,
  isNightWatch,
  isQuiet,
  isWithinQuietWindow,
  LIFE_SAFETY_DWELL_MS,
  LIFE_SAFETY_SOURCES,
  type LifeSafetySignal,
  MAX_DEFERRED_ITEMS,
  mayInterrupt,
  emptyNightLog,
  type NightDisposition,
  type NightLog,
  nightWatch,
  QUIET_END_HOUR,
  QUIET_START_HOUR,
  quietHoursGate,
  quietPeriodEnd,
  quietPeriodStart,
  quietPhase,
  type QuietWindow,
  recordDeferred,
  pruneNightLog,
  summarizeNight,
} from "./quietHours";

// Every Date here is built from explicit local components rather than a parsed
// string or an epoch offset, because the module deliberately reasons about the
// clock on the owner's wall. A UTC-derived fixture would pass on this machine
// and lie on his.
function local(
  year: number,
  monthIndex: number,
  day: number,
  hour: number,
  minute = 0,
  second = 0,
  ms = 0,
): Date {
  return new Date(year, monthIndex, day, hour, minute, second, ms);
}

// July 2026: the 27th is a Monday, the 28th a Tuesday. Two adjacent days is all
// the nightly-expiry cases need, and naming them keeps the regression test
// readable.
const MONDAY = { y: 2026, m: 6, d: 27 } as const;
const TUESDAY = { y: 2026, m: 6, d: 28 } as const;

function monday(hour: number, minute = 0, second = 0, ms = 0): Date {
  return local(MONDAY.y, MONDAY.m, MONDAY.d, hour, minute, second, ms);
}

function tuesday(hour: number, minute = 0, second = 0, ms = 0): Date {
  return local(TUESDAY.y, TUESDAY.m, TUESDAY.d, hour, minute, second, ms);
}

const WRAPPING_WINDOW: QuietWindow = { startHour: 22, endHour: 8 };

function signal(source: string, overrides: Partial<LifeSafetySignal> = {}): LifeSafetySignal {
  return {
    source,
    sustained_ms: 0,
    corroborating_sources: 0,
    resolved: false,
    ...overrides,
  };
}

// Every way a duration can arrive as something other than a number of
// milliseconds: a saturating counter, a divide-by-zero rate, a JSON null pushed
// through arithmetic upstream. Enumerated once so the guard is tested against
// all of them rather than the one that happened to be reported.
const NON_FINITE_DURATIONS = [
  Number.POSITIVE_INFINITY,
  Number.NEGATIVE_INFINITY,
  Number.NaN,
] as const;

function item(
  id: string,
  disposition: NightDisposition,
  overrides: Partial<DeferredNightItem> = {},
): DeferredNightItem {
  return {
    id,
    at_unix_ms: monday(3).getTime(),
    text: `${id} happened`,
    source: "runtime",
    trust: "runtime_observed",
    disposition,
    ...overrides,
  };
}

function logOf(items: DeferredNightItem[], dropped = 0): NightLog {
  return { period_start_unix_ms: monday(0).getTime(), items, dropped };
}

describe("the window constants", () => {
  it("spells out the owner's midnight-to-eight rule", () => {
    expect(QUIET_START_HOUR).toBe(0);
    expect(QUIET_END_HOUR).toBe(8);
    expect(DEFAULT_QUIET_WINDOW).toEqual({ startHour: 0, endHour: 8 });
  });
});

describe("isWithinQuietWindow", () => {
  it("is outside at 23:59:59, one second before silence", () => {
    expect(isWithinQuietWindow(monday(23, 59, 59))).toBe(false);
  });

  it("is inside the instant midnight lands", () => {
    expect(isWithinQuietWindow(monday(0, 0, 0, 0))).toBe(true);
  });

  it("is still inside at 07:59:59", () => {
    expect(isWithinQuietWindow(monday(7, 59, 59, 999))).toBe(true);
  });

  it("is OUTSIDE at 08:00:00 — the hard timer releases exclusively", () => {
    expect(isWithinQuietWindow(monday(8, 0, 0, 0))).toBe(false);
  });

  it("is outside through the working day", () => {
    expect(isWithinQuietWindow(monday(9))).toBe(false);
    expect(isWithinQuietWindow(monday(13, 30))).toBe(false);
    expect(isWithinQuietWindow(monday(19))).toBe(false);
  });

  it("treats a wrapping window as a union, not a range", () => {
    expect(isWithinQuietWindow(monday(21, 59, 59), WRAPPING_WINDOW)).toBe(false);
    expect(isWithinQuietWindow(monday(22), WRAPPING_WINDOW)).toBe(true);
    expect(isWithinQuietWindow(monday(23, 59, 59), WRAPPING_WINDOW)).toBe(true);
    expect(isWithinQuietWindow(monday(0), WRAPPING_WINDOW)).toBe(true);
    expect(isWithinQuietWindow(monday(3), WRAPPING_WINDOW)).toBe(true);
    expect(isWithinQuietWindow(monday(7, 59, 59), WRAPPING_WINDOW)).toBe(true);
    expect(isWithinQuietWindow(monday(8), WRAPPING_WINDOW)).toBe(false);
    expect(isWithinQuietWindow(monday(12), WRAPPING_WINDOW)).toBe(false);
  });

  it("honours a narrow non-wrapping window", () => {
    const narrow: QuietWindow = { startHour: 1, endHour: 5 };
    expect(isWithinQuietWindow(monday(0, 59, 59), narrow)).toBe(false);
    expect(isWithinQuietWindow(monday(1), narrow)).toBe(true);
    expect(isWithinQuietWindow(monday(4, 59, 59), narrow)).toBe(true);
    expect(isWithinQuietWindow(monday(5), narrow)).toBe(false);
  });
});

describe("quietPeriodStart", () => {
  it("anchors to today's midnight under the default window", () => {
    expect(quietPeriodStart(monday(3))).toBe(monday(0).getTime());
    expect(quietPeriodStart(monday(9, 37, 12, 345))).toBe(monday(0).getTime());
  });

  it("zeroes minutes, seconds and milliseconds", () => {
    const start = new Date(quietPeriodStart(monday(14, 22, 55, 777)));
    expect([start.getHours(), start.getMinutes(), start.getSeconds(), start.getMilliseconds()]).toEqual([0, 0, 0, 0]);
  });

  it("anchors to YESTERDAY's start when now precedes today's start hour", () => {
    // 03:00 under a 22→08 window belongs to the period that opened last night.
    expect(quietPeriodStart(tuesday(3), WRAPPING_WINDOW)).toBe(monday(22).getTime());
    expect(quietPeriodStart(tuesday(7, 59, 59), WRAPPING_WINDOW)).toBe(monday(22).getTime());
  });

  it("anchors to today's start once now has reached it", () => {
    expect(quietPeriodStart(monday(22, 0, 0, 0), WRAPPING_WINDOW)).toBe(monday(22).getTime());
    expect(quietPeriodStart(monday(23, 45), WRAPPING_WINDOW)).toBe(monday(22).getTime());
  });

  it("steps back across a month boundary by date, not by subtracting 24h", () => {
    expect(quietPeriodStart(local(2026, 7, 1, 3), WRAPPING_WINDOW)).toBe(local(2026, 6, 31, 22).getTime());
  });

  it("returns the same anchor for every instant in one period", () => {
    const anchor = quietPeriodStart(monday(0, 0, 0, 0));
    expect(quietPeriodStart(monday(0, 0, 0, 1))).toBe(anchor);
    expect(quietPeriodStart(monday(7, 59, 59, 999))).toBe(anchor);
    expect(quietPeriodStart(monday(8))).toBe(anchor);
    expect(quietPeriodStart(monday(23, 59, 59, 999))).toBe(anchor);
    expect(quietPeriodStart(tuesday(0))).not.toBe(anchor);
  });
});

describe("quietPeriodEnd", () => {
  it("anchors to today's end hour once now has reached it", () => {
    expect(quietPeriodEnd(monday(8, 0, 0, 0))).toBe(monday(8).getTime());
    expect(quietPeriodEnd(monday(9, 37, 12, 345))).toBe(monday(8).getTime());
    expect(quietPeriodEnd(monday(23, 59, 59, 999))).toBe(monday(8).getTime());
  });

  it("anchors to YESTERDAY's end while now still precedes today's end hour", () => {
    // 03:00 Tuesday: the release that governs it is the one that happened at
    // 08:00 Monday, not the one still eight hours away.
    expect(quietPeriodEnd(tuesday(3))).toBe(monday(8).getTime());
    expect(quietPeriodEnd(tuesday(0, 0, 0, 0))).toBe(monday(8).getTime());
    expect(quietPeriodEnd(tuesday(7, 59, 59, 999))).toBe(monday(8).getTime());
  });

  it("zeroes minutes, seconds and milliseconds", () => {
    const end = new Date(quietPeriodEnd(monday(14, 22, 55, 777)));
    expect([end.getHours(), end.getMinutes(), end.getSeconds(), end.getMilliseconds()]).toEqual([8, 0, 0, 0]);
  });

  it("steps back across a month boundary by date, not by subtracting 24h", () => {
    expect(quietPeriodEnd(local(2026, 7, 1, 3))).toBe(local(2026, 6, 31, 8).getTime());
    expect(quietPeriodEnd(local(2026, 7, 1, 3), WRAPPING_WINDOW)).toBe(local(2026, 6, 31, 8).getTime());
  });

  it("honours a caller-supplied end hour", () => {
    const narrow: QuietWindow = { startHour: 1, endHour: 5 };
    expect(quietPeriodEnd(monday(5, 0, 0, 0), narrow)).toBe(monday(5).getTime());
    expect(quietPeriodEnd(monday(12), narrow)).toBe(monday(5).getTime());
    // Before 05:00 the governing release is yesterday's.
    expect(quietPeriodEnd(monday(0, 30), narrow)).toBe(local(2026, 6, 26, 5).getTime());
  });

  it("lands on the window's exclusive edge, so the two agree about 08:00", () => {
    expect(isWithinQuietWindow(new Date(quietPeriodEnd(monday(9))))).toBe(false);
    expect(isWithinQuietWindow(new Date(quietPeriodEnd(monday(9)) - 1))).toBe(true);
  });

  it("returns the same anchor for every instant governed by one release", () => {
    const anchor = quietPeriodEnd(monday(8, 0, 0, 0));
    expect(quietPeriodEnd(monday(8, 0, 0, 1))).toBe(anchor);
    expect(quietPeriodEnd(monday(23, 59, 59, 999))).toBe(anchor);
    expect(quietPeriodEnd(tuesday(7, 59, 59, 999))).toBe(anchor);
    expect(quietPeriodEnd(tuesday(8))).not.toBe(anchor);
  });
});

describe("quietPhase", () => {
  it("is silent inside the window regardless of acknowledgement", () => {
    expect(quietPhase({ now: monday(3), lastOpenedAtMs: null })).toBe("silent");
    expect(quietPhase({ now: monday(3), lastOpenedAtMs: monday(2).getTime() })).toBe("silent");
    expect(quietPhase({ now: monday(0, 0, 0, 0), lastOpenedAtMs: null })).toBe("silent");
    expect(quietPhase({ now: monday(7, 59, 59), lastOpenedAtMs: null })).toBe("silent");
  });

  it("holds at 08:00 exactly — the timer stopped, the silence did not", () => {
    expect(quietPhase({ now: monday(8, 0, 0, 0), lastOpenedAtMs: null })).toBe("holding");
  });

  it("holds at 09:00 when the app has never been opened", () => {
    expect(quietPhase({ now: monday(9), lastOpenedAtMs: null })).toBe("holding");
  });

  it("holds at 09:00 when the last open predates this period's start", () => {
    expect(quietPhase({ now: monday(9), lastOpenedAtMs: monday(0).getTime() - 1 })).toBe("holding");
  });

  it("is off once the app was opened within this period", () => {
    expect(quietPhase({ now: monday(9), lastOpenedAtMs: monday(8, 30).getTime() })).toBe("off");
  });

  it("counts an open landing exactly on the period END, to the millisecond", () => {
    expect(quietPhase({ now: monday(9), lastOpenedAtMs: monday(8, 0, 0, 0).getTime() })).toBe("off");
    // One millisecond earlier is still inside the silence, and an act inside the
    // silence is not the owner showing up.
    expect(quietPhase({ now: monday(9), lastOpenedAtMs: monday(7, 59, 59, 999).getTime() })).toBe("holding");
  });

  it("REGRESSION: a 00:20 question does NOT satisfy that same night's hold", () => {
    // The alarm-clock bug. He asks one thing before bed; if that open counted,
    // then at 08:00:00 sharp — with no further act from him — every withheld
    // surface releases at once and the overnight brief is narrated into a dark
    // bedroom. The hold is anchored to the window's END for exactly this reason.
    const askedInTheDark = monday(0, 20).getTime();
    expect(quietPhase({ now: monday(0, 20), lastOpenedAtMs: askedInTheDark })).toBe("silent");
    expect(quietPhase({ now: monday(8, 0, 0, 0), lastOpenedAtMs: askedInTheDark })).toBe("holding");
    expect(quietPhase({ now: monday(8, 0, 0, 1), lastOpenedAtMs: askedInTheDark })).toBe("holding");
    expect(quietPhase({ now: monday(11), lastOpenedAtMs: askedInTheDark })).toBe("holding");
    // She waits however long it takes, not until a clock says she may speak.
    expect(quietPhase({ now: monday(19), lastOpenedAtMs: askedInTheDark })).toBe("holding");
    // An open performed after the silence lifted is the act that counts.
    expect(quietPhase({ now: monday(11), lastOpenedAtMs: monday(9).getTime() })).toBe("off");
  });

  it("holds after an in-window open under a wrapping window too", () => {
    // 23:30 is inside a 22→08 window, so the same rule applies: the release the
    // open must beat is 08:00 the next morning, not 22:00 the night before.
    const askedAtNight = monday(23, 30).getTime();
    expect(quietPhase({ now: monday(23, 30), lastOpenedAtMs: askedAtNight, window: WRAPPING_WINDOW })).toBe("silent");
    expect(quietPhase({ now: tuesday(8, 0, 0, 0), lastOpenedAtMs: askedAtNight, window: WRAPPING_WINDOW })).toBe("holding");
    expect(quietPhase({ now: tuesday(9), lastOpenedAtMs: tuesday(8, 30).getTime(), window: WRAPPING_WINDOW })).toBe("off");
  });

  it("stays off for the rest of the day after a morning open", () => {
    const opened = monday(9, 15).getTime();
    expect(quietPhase({ now: monday(14), lastOpenedAtMs: opened })).toBe("off");
    expect(quietPhase({ now: monday(23, 59, 59), lastOpenedAtMs: opened })).toBe("off");
  });

  it("REGRESSION: Monday's 10:00 open does not satisfy Tuesday's hold", () => {
    const openedMonday = monday(10).getTime();
    // Same day: he has seen it, she may speak.
    expect(quietPhase({ now: monday(11), lastOpenedAtMs: openedMonday })).toBe("off");
    // Tuesday's silence lifts at 08:00, but yesterday's open is stale — she
    // waits for him to show up again rather than briefing an empty room.
    expect(quietPhase({ now: tuesday(3), lastOpenedAtMs: openedMonday })).toBe("silent");
    expect(quietPhase({ now: tuesday(8), lastOpenedAtMs: openedMonday })).toBe("holding");
    expect(quietPhase({ now: tuesday(9), lastOpenedAtMs: openedMonday })).toBe("holding");
    expect(quietPhase({ now: tuesday(17), lastOpenedAtMs: openedMonday })).toBe("holding");
  });

  it("expires acknowledgement nightly under a wrapping window too", () => {
    const openedMonday = monday(10).getTime();
    expect(quietPhase({ now: tuesday(9), lastOpenedAtMs: openedMonday, window: WRAPPING_WINDOW })).toBe("holding");
    expect(quietPhase({ now: monday(23), lastOpenedAtMs: openedMonday, window: WRAPPING_WINDOW })).toBe("silent");
  });
});

describe("isQuiet", () => {
  it("treats both silent and holding as quiet", () => {
    expect(isQuiet("silent")).toBe(true);
    expect(isQuiet("holding")).toBe(true);
    expect(isQuiet("off")).toBe(false);
  });
});

describe("mayInterrupt", () => {
  it("blocks routine unprompted output while quiet", () => {
    expect(mayInterrupt("silent", "routine")).toBe(false);
    expect(mayInterrupt("holding", "routine")).toBe(false);
  });

  it("defaults to routine when no severity is supplied", () => {
    expect(mayInterrupt("silent")).toBe(false);
    expect(mayInterrupt("holding")).toBe(false);
    expect(mayInterrupt("off")).toBe(true);
  });

  it("allows routine output once the phase is off", () => {
    expect(mayInterrupt("off", "routine")).toBe(true);
  });

  it("lets life safety through in every phase", () => {
    expect(mayInterrupt("silent", "life_safety")).toBe(true);
    expect(mayInterrupt("holding", "life_safety")).toBe(true);
    expect(mayInterrupt("off", "life_safety")).toBe(true);
  });
});

describe("isLifeSafetySource", () => {
  it("accepts every source on the break-glass list", () => {
    for (const source of LIFE_SAFETY_SOURCES) {
      expect(isLifeSafetySource(source)).toBe(true);
    }
  });

  it("normalises case and surrounding whitespace", () => {
    expect(isLifeSafetySource("  Smoke_Detector ")).toBe(true);
    expect(isLifeSafetySource("PERSONAL_MEDICAL_ALERT")).toBe(true);
  });

  it("rejects everything else, however alarming it sounds", () => {
    expect(isLifeSafetySource("production_outage")).toBe(false);
    expect(isLifeSafetySource("urgent")).toBe(false);
    expect(isLifeSafetySource("critical")).toBe(false);
    expect(isLifeSafetySource("motion_sensor")).toBe(false);
    expect(isLifeSafetySource("")).toBe(false);
  });
});

describe("isConfirmedLifeSafety", () => {
  it("rejects a smoke alarm that has not dwelt long enough", () => {
    expect(isConfirmedLifeSafety(signal("smoke_detector", { sustained_ms: 0 }))).toBe(false);
    expect(isConfirmedLifeSafety(signal("smoke_detector", { sustained_ms: 29_999 }))).toBe(false);
  });

  it("confirms a smoke alarm at and beyond its dwell", () => {
    expect(isConfirmedLifeSafety(signal("smoke_detector", { sustained_ms: 30_000 }))).toBe(true);
    expect(isConfirmedLifeSafety(signal("smoke_detector", { sustained_ms: 600_000 }))).toBe(true);
  });

  for (const [source, dwell] of Object.entries(LIFE_SAFETY_DWELL_MS)) {
    if (!Number.isFinite(dwell)) continue;
    it(`holds ${source} to its ${dwell}ms dwell boundary`, () => {
      if (dwell > 0) {
        expect(isConfirmedLifeSafety(signal(source, { sustained_ms: dwell - 1 }))).toBe(false);
      }
      expect(isConfirmedLifeSafety(signal(source, { sustained_ms: dwell }))).toBe(true);
    });
  }

  it("never confirms a resolved signal, however long it ran", () => {
    expect(
      isConfirmedLifeSafety(signal("smoke_detector", { sustained_ms: 3_600_000, resolved: true })),
    ).toBe(false);
  });

  it("lets resolution beat corroboration", () => {
    expect(
      isConfirmedLifeSafety(
        signal("carbon_monoxide_detector", {
          sustained_ms: CORROBORATED_DWELL_MS,
          corroborating_sources: 3,
          resolved: true,
        }),
      ),
    ).toBe(false);
  });

  it("confirms a medical alert instantly — the button press IS the confirmation", () => {
    expect(isConfirmedLifeSafety(signal("personal_medical_alert", { sustained_ms: 0 }))).toBe(true);
  });

  it("never confirms intrusion on dwell alone", () => {
    expect(LIFE_SAFETY_DWELL_MS.intrusion_confirmed).toBe(Number.POSITIVE_INFINITY);
    expect(isConfirmedLifeSafety(signal("intrusion_confirmed", { sustained_ms: 60_000 }))).toBe(false);
    expect(
      isConfirmedLifeSafety(signal("intrusion_confirmed", { sustained_ms: 86_400_000 })),
    ).toBe(false);
    expect(
      isConfirmedLifeSafety(signal("intrusion_confirmed", { sustained_ms: Number.MAX_SAFE_INTEGER })),
    ).toBe(false);
  });

  it("confirms intrusion only with a corroborating sensor that has also dwelt", () => {
    expect(
      isConfirmedLifeSafety(
        signal("intrusion_confirmed", { sustained_ms: CORROBORATED_DWELL_MS, corroborating_sources: 1 }),
      ),
    ).toBe(true);
  });

  it("never confirms a source off the allow-list, no matter how sustained or corroborated", () => {
    expect(
      isConfirmedLifeSafety(
        signal("motion_sensor", { sustained_ms: 86_400_000, corroborating_sources: 5 }),
      ),
    ).toBe(false);
    expect(
      isConfirmedLifeSafety(
        signal("production_outage", { sustained_ms: 86_400_000, corroborating_sources: 9 }),
      ),
    ).toBe(false);
  });

  it("normalises the source before judging it", () => {
    expect(isConfirmedLifeSafety(signal(" Gas_Leak_Detector ", { sustained_ms: 20_000 }))).toBe(true);
  });
});

describe("hush must not blind her", () => {
  it("REGRESSION: an acknowledged CO alarm that is still sounding STILL confirms", () => {
    // Hush on a UL 2034 CO alarm silences the sounder for around ten minutes
    // while gas is still present and still rising. Treating that press as
    // resolution means one half-asleep jab blinds Eevee for the rest of a real
    // event, and he goes back to sleep in a filling house.
    expect(
      isConfirmedLifeSafety(
        signal("carbon_monoxide_detector", {
          sustained_ms: 20_000,
          acknowledged: true,
          resolved: false,
        }),
      ),
    ).toBe(true);
    expect(
      classifyLifeSafety(
        signal("carbon_monoxide_detector", {
          sustained_ms: 20_000,
          acknowledged: true,
          resolved: false,
        }),
      ),
    ).toBe("life_safety");
  });

  it("lets an acknowledged signal wake him from inside the window", () => {
    const stillGassing = classifyLifeSafety(
      signal("gas_leak_detector", { sustained_ms: 20_000, acknowledged: true }),
    );
    expect(mayInterrupt("silent", stillGassing)).toBe(true);
  });

  it("acknowledges every source without suppressing any of them", () => {
    for (const source of LIFE_SAFETY_SOURCES) {
      const dwell = LIFE_SAFETY_DWELL_MS[source];
      if (!Number.isFinite(dwell)) continue;
      expect(isConfirmedLifeSafety(signal(source, { sustained_ms: dwell, acknowledged: true }))).toBe(true);
    }
  });

  it("suppresses on resolution alone, sustained or not", () => {
    expect(
      isConfirmedLifeSafety(signal("carbon_monoxide_detector", { sustained_ms: 3_600_000, resolved: true })),
    ).toBe(false);
    expect(
      isConfirmedLifeSafety(
        signal("carbon_monoxide_detector", {
          sustained_ms: 3_600_000,
          resolved: true,
          acknowledged: true,
        }),
      ),
    ).toBe(false);
    // Resolution is the ONLY suppressor: unacknowledged and unresolved confirms.
    expect(
      isConfirmedLifeSafety(
        signal("carbon_monoxide_detector", { sustained_ms: 3_600_000, acknowledged: false }),
      ),
    ).toBe(true);
  });
});

describe("the corroborated dwell floor", () => {
  it("REGRESSION: five linked detectors echoing burnt toast do NOT confirm instantly", () => {
    // Interconnected smoke alarms are the normal residential install: when one
    // sounds they all sound, simultaneously, by design. So the first evaluation
    // of a burnt-toast alarm arrives as sustained_ms 0 with five corroborators,
    // and a bare `corroborating_sources > 0` check hands that a full-volume 3am
    // interrupt zero milliseconds after the first chirp.
    expect(
      isConfirmedLifeSafety(signal("smoke_detector", { sustained_ms: 0, corroborating_sources: 5 })),
    ).toBe(false);
    expect(
      isConfirmedLifeSafety(
        signal("smoke_detector", { sustained_ms: CORROBORATED_DWELL_MS - 1, corroborating_sources: 5 }),
      ),
    ).toBe(false);
  });

  it("confirms once the corroborated signal has held for the floor", () => {
    expect(
      isConfirmedLifeSafety(
        signal("smoke_detector", { sustained_ms: CORROBORATED_DWELL_MS, corroborating_sources: 1 }),
      ),
    ).toBe(true);
    expect(
      isConfirmedLifeSafety(
        signal("smoke_detector", { sustained_ms: CORROBORATED_DWELL_MS + 1, corroborating_sources: 1 }),
      ),
    ).toBe(true);
  });

  it("still lets corroboration beat the solo dwell — the floor lowers the bar, it does not remove it", () => {
    expect(CORROBORATED_DWELL_MS).toBeGreaterThan(0);
    expect(CORROBORATED_DWELL_MS).toBeLessThan(LIFE_SAFETY_DWELL_MS.smoke_detector);
    const atTheFloor = CORROBORATED_DWELL_MS;
    expect(
      isConfirmedLifeSafety(signal("smoke_detector", { sustained_ms: atTheFloor, corroborating_sources: 2 })),
    ).toBe(true);
    // The same instant, uncorroborated, is still just a sensor twitching.
    expect(isConfirmedLifeSafety(signal("smoke_detector", { sustained_ms: atTheFloor }))).toBe(false);
  });

  it("applies the floor to every source, including the ones with a shorter solo dwell", () => {
    // personal_medical_alert has a zero solo dwell — a button press IS the
    // confirmation — so corroboration must never make it slower.
    expect(
      isConfirmedLifeSafety(signal("personal_medical_alert", { sustained_ms: 0, corroborating_sources: 0 })),
    ).toBe(true);
    for (const source of ["carbon_monoxide_detector", "gas_leak_detector", "water_leak_shutoff"]) {
      expect(
        isConfirmedLifeSafety(signal(source, { sustained_ms: CORROBORATED_DWELL_MS - 1, corroborating_sources: 3 })),
      ).toBe(false);
      expect(
        isConfirmedLifeSafety(signal(source, { sustained_ms: CORROBORATED_DWELL_MS, corroborating_sources: 3 })),
      ).toBe(true);
    }
  });

  it("does not let corroboration promote a source off the allow-list", () => {
    expect(
      isConfirmedLifeSafety(
        signal("motion_sensor", { sustained_ms: 86_400_000, corroborating_sources: 5 }),
      ),
    ).toBe(false);
  });
});

describe("non-finite durations", () => {
  it("REGRESSION: an infinite sustained_ms does not self-confirm against the intrusion sentinel", () => {
    // `intrusion_confirmed` carries POSITIVE_INFINITY as the sentinel for "no
    // dwell can ever satisfy this", and `Infinity >= Infinity` is true — so a
    // saturating counter used to buy a single-trip intrusion sensor a 3am
    // interrupt with no corroboration at all.
    expect(
      isConfirmedLifeSafety(signal("intrusion_confirmed", { sustained_ms: Number.POSITIVE_INFINITY })),
    ).toBe(false);
    expect(
      isConfirmedLifeSafety(signal("intrusion_confirmed", { sustained_ms: Number.NaN })),
    ).toBe(false);
    expect(
      classifyLifeSafety(signal("intrusion_confirmed", { sustained_ms: Number.POSITIVE_INFINITY })),
    ).toBe("routine");
  });

  it("never confirms ANY source on a non-finite sustained_ms, corroborated or not", () => {
    for (const source of LIFE_SAFETY_SOURCES) {
      for (const bogus of NON_FINITE_DURATIONS) {
        expect(isConfirmedLifeSafety(signal(source, { sustained_ms: bogus }))).toBe(false);
        expect(
          isConfirmedLifeSafety(signal(source, { sustained_ms: bogus, corroborating_sources: 4 })),
        ).toBe(false);
      }
    }
  });

  it("keeps a non-finite signal out of the 3am interrupt path entirely", () => {
    for (const bogus of NON_FINITE_DURATIONS) {
      expect(mayInterrupt("silent", classifyLifeSafety(signal("smoke_detector", { sustained_ms: bogus })))).toBe(false);
    }
  });
});

describe("classifyLifeSafety", () => {
  it("promotes only confirmed signals", () => {
    expect(classifyLifeSafety(signal("smoke_detector", { sustained_ms: 30_000 }))).toBe("life_safety");
    expect(classifyLifeSafety(signal("smoke_detector", { sustained_ms: 1_000 }))).toBe("routine");
    expect(classifyLifeSafety(signal("production_outage", { sustained_ms: 999_999 }))).toBe("routine");
  });

  it("is the only route by which anything wakes the owner at 3am", () => {
    const nuisance = classifyLifeSafety(signal("smoke_detector", { sustained_ms: 5_000 }));
    const fire = classifyLifeSafety(signal("smoke_detector", { sustained_ms: 45_000 }));
    expect(mayInterrupt("silent", nuisance)).toBe(false);
    expect(mayInterrupt("silent", fire)).toBe(true);
  });
});

describe("recordDeferred", () => {
  it("appends and preserves the period anchor", () => {
    const log = logOf([]);
    const next = recordDeferred(log, item("a", "handled"));
    expect(next.items.map((entry) => entry.id)).toEqual(["a"]);
    expect(next.period_start_unix_ms).toBe(log.period_start_unix_ms);
    expect(next.dropped).toBe(0);
  });

  it("does not mutate the log it was given", () => {
    const log = logOf([item("a", "handled")]);
    recordDeferred(log, item("b", "handled"));
    expect(log.items.map((entry) => entry.id)).toEqual(["a"]);
  });

  it("dedupes by id and returns the log untouched", () => {
    const log = logOf([item("a", "handled")]);
    const next = recordDeferred(log, item("a", "needs_owner", { text: "different text" }));
    expect(next).toBe(log);
    expect(next.items).toHaveLength(1);
  });

  it("evicts informational before needs_owner at the cap, and counts the drop", () => {
    let log = logOf([item("info-0", "informational")]);
    for (let index = 1; index < MAX_DEFERRED_ITEMS; index += 1) {
      log = recordDeferred(log, item(`owner-${index}`, "needs_owner"));
    }
    expect(log.items).toHaveLength(MAX_DEFERRED_ITEMS);
    expect(log.dropped).toBe(0);

    const full = recordDeferred(log, item("owner-new", "needs_owner"));
    expect(full.items).toHaveLength(MAX_DEFERRED_ITEMS);
    expect(full.items.some((entry) => entry.id === "info-0")).toBe(false);
    expect(full.items.some((entry) => entry.id === "owner-new")).toBe(true);
    expect(full.items.some((entry) => entry.id === "owner-1")).toBe(true);
    expect(full.dropped).toBe(1);
  });

  it("evicts the oldest informational item first", () => {
    let log = logOf([]);
    log = recordDeferred(log, item("info-first", "informational"));
    for (let index = 1; index < MAX_DEFERRED_ITEMS - 1; index += 1) {
      log = recordDeferred(log, item(`owner-${index}`, "needs_owner"));
    }
    log = recordDeferred(log, item("info-second", "informational"));
    expect(log.items).toHaveLength(MAX_DEFERRED_ITEMS);

    const full = recordDeferred(log, item("owner-new", "needs_owner"));
    expect(full.items.some((entry) => entry.id === "info-first")).toBe(false);
    expect(full.items.some((entry) => entry.id === "info-second")).toBe(true);
    expect(full.dropped).toBe(1);
  });

  it("drops the oldest and still counts it when everything needs the owner", () => {
    let log = logOf([]);
    for (let index = 0; index < MAX_DEFERRED_ITEMS; index += 1) {
      log = recordDeferred(log, item(`owner-${index}`, "needs_owner"));
    }
    const full = recordDeferred(log, item("owner-new", "needs_owner"));
    expect(full.items).toHaveLength(MAX_DEFERRED_ITEMS);
    expect(full.items[0]?.id).toBe("owner-1");
    expect(full.items[MAX_DEFERRED_ITEMS - 1]?.id).toBe("owner-new");
    expect(full.dropped).toBe(1);
  });

  it("accumulates the drop count across repeated overflow", () => {
    let log = logOf([]);
    for (let index = 0; index < MAX_DEFERRED_ITEMS + 3; index += 1) {
      log = recordDeferred(log, item(`owner-${index}`, "needs_owner"));
    }
    expect(log.items).toHaveLength(MAX_DEFERRED_ITEMS);
    expect(log.dropped).toBe(3);
  });

  it("does not treat handled items as evictable filler", () => {
    let log = logOf([]);
    for (let index = 0; index < MAX_DEFERRED_ITEMS; index += 1) {
      log = recordDeferred(log, item(`handled-${index}`, "handled"));
    }
    const full = recordDeferred(log, item("handled-new", "handled"));
    expect(full.items[0]?.id).toBe("handled-1");
    expect(full.dropped).toBe(1);
  });
});

describe("emptyNightLog / pruneNightLog", () => {
  it("starts empty at the given anchor", () => {
    const log = emptyNightLog(monday(0).getTime());
    expect(log).toEqual({ period_start_unix_ms: monday(0).getTime(), items: [], dropped: 0 });
  });

  it("keeps a log that belongs to the current period", () => {
    const log = logOf([item("a", "handled")], 2);
    expect(pruneNightLog(log, monday(0).getTime())).toBe(log);
  });

  it("discards a log from a previous period, drop count included", () => {
    const log = logOf([item("a", "handled"), item("b", "needs_owner")], 4);
    const pruned = pruneNightLog(log, tuesday(0).getTime());
    expect(pruned.period_start_unix_ms).toBe(tuesday(0).getTime());
    expect(pruned.items).toEqual([]);
    expect(pruned.dropped).toBe(0);
  });
});

describe("summarizeNight", () => {
  it("reports nothing, plainly, when nothing was withheld", () => {
    const summary = summarizeNight(logOf([]));
    expect(summary.reportable).toBe(false);
    expect(summary.headline).toBe("Nothing overnight.");
    expect(summary.handled).toEqual([]);
    expect(summary.needs_owner).toEqual([]);
    expect(summary.informational).toEqual([]);
  });

  it("carries the drop count even when there is nothing to report", () => {
    expect(summarizeNight(logOf([], 7)).dropped).toBe(7);
  });

  it("singularises one item that needs him", () => {
    expect(summarizeNight(logOf([item("a", "needs_owner")])).headline).toBe("1 thing needs you.");
  });

  it("pluralises several items that need him", () => {
    const log = logOf([
      item("a", "needs_owner"),
      item("b", "needs_owner"),
      item("c", "needs_owner"),
    ]);
    expect(summarizeNight(log).headline).toBe("3 things need you.");
  });

  it("singularises and pluralises handled work", () => {
    expect(summarizeNight(logOf([item("a", "handled")])).headline).toBe("1 was handled.");
    expect(summarizeNight(logOf([item("a", "handled"), item("b", "handled")])).headline).toBe(
      "2 were handled.",
    );
  });

  it("leads with what needs him", () => {
    const log = logOf([
      item("h1", "handled"),
      item("h2", "handled"),
      item("o1", "needs_owner"),
    ]);
    expect(summarizeNight(log).headline).toBe("1 thing needs you, 2 were handled.");
  });

  it("mentions informational items only when they are all there is", () => {
    expect(summarizeNight(logOf([item("i1", "informational")])).headline).toBe("1 item.");
    expect(
      summarizeNight(
        logOf([item("i1", "informational"), item("i2", "informational"), item("i3", "informational"), item("i4", "informational")]),
      ).headline,
    ).toBe("4 items.");
  });

  it("keeps informational items in the payload even when the headline omits them", () => {
    const log = logOf([item("o1", "needs_owner"), item("i1", "informational")]);
    const summary = summarizeNight(log);
    expect(summary.headline).toBe("1 thing needs you.");
    expect(summary.informational.map((entry) => entry.id)).toEqual(["i1"]);
  });

  it("partitions every item into exactly one bucket", () => {
    const log = logOf([
      item("o1", "needs_owner"),
      item("h1", "handled"),
      item("i1", "informational"),
      item("h2", "handled"),
    ]);
    const summary = summarizeNight(log);
    expect(summary.reportable).toBe(true);
    expect(summary.needs_owner.map((entry) => entry.id)).toEqual(["o1"]);
    expect(summary.handled.map((entry) => entry.id)).toEqual(["h1", "h2"]);
    expect(summary.informational.map((entry) => entry.id)).toEqual(["i1"]);
    expect(
      summary.needs_owner.length + summary.handled.length + summary.informational.length,
    ).toBe(log.items.length);
  });
});

describe("quietHoursGate", () => {
  beforeEach(() => {
    quietHoursGate.reset();
  });

  it("starts silent overnight and blocks routine noise", () => {
    expect(quietHoursGate.phase(monday(3))).toBe("silent");
    expect(quietHoursGate.mayInterrupt(monday(3))).toBe(false);
    expect(quietHoursGate.mayInterrupt(monday(3), "routine")).toBe(false);
    expect(quietHoursGate.mayInterrupt(monday(3), "life_safety")).toBe(true);
  });

  it("keeps holding past 08:00 until the owner actually opens the app", () => {
    expect(quietHoursGate.phase(monday(9))).toBe("holding");
    expect(quietHoursGate.mayInterrupt(monday(9))).toBe(false);
    quietHoursGate.markOpened(monday(9).getTime());
    expect(quietHoursGate.phase(monday(9))).toBe("off");
    expect(quietHoursGate.mayInterrupt(monday(9))).toBe(true);
  });

  it("does not let an open flip the phase while the window is still on", () => {
    quietHoursGate.markOpened(monday(3).getTime());
    expect(quietHoursGate.phase(monday(3))).toBe("silent");
    expect(quietHoursGate.mayInterrupt(monday(3))).toBe(false);
  });

  it("hands over the night's summary exactly once per period", () => {
    quietHoursGate.defer(monday(2), item("o1", "needs_owner"));
    quietHoursGate.defer(monday(3), item("h1", "handled"));
    quietHoursGate.markOpened(monday(9).getTime());

    const summary = quietHoursGate.peekSummary(monday(9));
    expect(summary?.reportable).toBe(true);
    expect(summary?.headline).toBe("1 thing needs you, 1 was handled.");
    expect(summary?.needs_owner.map((entry) => entry.id)).toEqual(["o1"]);

    quietHoursGate.commitSummary(monday(9));
    expect(quietHoursGate.peekSummary(monday(9))).toBeNull();
    expect(quietHoursGate.peekSummary(monday(11))).toBeNull();
  });

  it("withholds the summary while the phase is not off", () => {
    quietHoursGate.defer(monday(2), item("o1", "needs_owner"));
    // Inside the window: nothing unprompted, summary included.
    expect(quietHoursGate.peekSummary(monday(3))).toBeNull();
    // Past 08:00 but unacknowledged: still nothing.
    expect(quietHoursGate.peekSummary(monday(9))).toBeNull();
    // A refused peek must not burn the once-per-period budget, nor leave the
    // in-flight flag set and wedge the night shut.
    expect(quietHoursGate.summaryDeliveredForPeriodMs).toBeNull();
    expect(quietHoursGate.inFlightPeriodMs).toBeNull();
    quietHoursGate.markOpened(monday(9).getTime());
    expect(quietHoursGate.peekSummary(monday(9))?.headline).toBe("1 thing needs you.");
  });

  it("returns null rather than filler when nothing was withheld", () => {
    quietHoursGate.markOpened(monday(9).getTime());
    expect(quietHoursGate.peekSummary(monday(9))).toBeNull();
  });

  it("keeps deferring while quiet and reports it on the late morning open", () => {
    quietHoursGate.defer(monday(1), item("o1", "needs_owner"));
    quietHoursGate.defer(monday(9, 30), item("o2", "needs_owner"));
    // He surfaces at noon; the hold is what carried the 09:30 item, not the clock.
    quietHoursGate.markOpened(monday(12).getTime());
    const summary = quietHoursGate.peekSummary(monday(12));
    expect(summary?.needs_owner.map((entry) => entry.id)).toEqual(["o1", "o2"]);
  });

  it("REGRESSION: yesterday's open does not release tonight's hold or tonight's summary", () => {
    quietHoursGate.markOpened(monday(10).getTime());
    expect(quietHoursGate.phase(monday(11))).toBe("off");

    quietHoursGate.defer(tuesday(2), item("t1", "needs_owner"));
    expect(quietHoursGate.phase(tuesday(9))).toBe("holding");
    expect(quietHoursGate.mayInterrupt(tuesday(9))).toBe(false);
    expect(quietHoursGate.peekSummary(tuesday(9))).toBeNull();

    quietHoursGate.markOpened(tuesday(9).getTime());
    expect(quietHoursGate.peekSummary(tuesday(9))?.needs_owner.map((entry) => entry.id)).toEqual(["t1"]);
  });

  it("REGRESSION: a 00:20 open leaves the gate holding at 08:00 sharp", () => {
    // The gate-level statement of the alarm-clock bug: he asks something at
    // 00:20, and the overnight brief must NOT narrate itself into a dark bedroom
    // the instant the timer releases.
    quietHoursGate.defer(monday(1), item("o1", "needs_owner"));
    quietHoursGate.markOpened(monday(0, 20).getTime());

    expect(quietHoursGate.phase(monday(8, 0, 0, 0))).toBe("holding");
    expect(quietHoursGate.mayInterrupt(monday(8, 0, 0, 0))).toBe(false);
    expect(quietHoursGate.peekSummary(monday(8, 0, 0, 0))).toBeNull();

    expect(quietHoursGate.phase(monday(11))).toBe("holding");
    expect(quietHoursGate.peekSummary(monday(11))).toBeNull();

    // He gets up and opens the app. Now, and only now, she speaks.
    quietHoursGate.markOpened(monday(11, 5).getTime());
    expect(quietHoursGate.phase(monday(11, 5))).toBe("off");
    expect(quietHoursGate.peekSummary(monday(11, 5))?.needs_owner.map((entry) => entry.id)).toEqual(["o1"]);
  });

  it("discards a stale night's items when a new period starts deferring", () => {
    quietHoursGate.defer(monday(2), item("m1", "needs_owner"));
    quietHoursGate.defer(tuesday(2), item("t1", "handled"));
    quietHoursGate.markOpened(tuesday(9).getTime());
    const summary = quietHoursGate.peekSummary(tuesday(9));
    expect(summary?.handled.map((entry) => entry.id)).toEqual(["t1"]);
    expect(summary?.needs_owner).toEqual([]);
  });

  it("re-arms the summary for the following night", () => {
    quietHoursGate.defer(monday(2), item("m1", "handled"));
    quietHoursGate.markOpened(monday(9).getTime());
    expect(quietHoursGate.peekSummary(monday(9))).not.toBeNull();
    quietHoursGate.commitSummary(monday(9));
    expect(quietHoursGate.peekSummary(monday(9))).toBeNull();

    quietHoursGate.defer(tuesday(2), item("t1", "handled"));
    quietHoursGate.markOpened(tuesday(9).getTime());
    expect(quietHoursGate.peekSummary(tuesday(9))?.handled.map((entry) => entry.id)).toEqual(["t1"]);
  });

  it("dedupes a repeated defer within one night", () => {
    quietHoursGate.defer(monday(2), item("o1", "needs_owner"));
    quietHoursGate.defer(monday(3), item("o1", "needs_owner"));
    quietHoursGate.markOpened(monday(9).getTime());
    expect(quietHoursGate.peekSummary(monday(9))?.needs_owner).toHaveLength(1);
  });

  it("resets every field, so one test cannot leak into the next", () => {
    quietHoursGate.defer(monday(2), item("o1", "needs_owner"));
    quietHoursGate.markOpened(monday(9).getTime());
    expect(quietHoursGate.peekSummary(monday(9))).not.toBeNull();

    quietHoursGate.reset();
    expect(quietHoursGate.lastOpenedAtMs).toBeNull();
    expect(quietHoursGate.summaryDeliveredForPeriodMs).toBeNull();
    expect(quietHoursGate.inFlightPeriodMs).toBeNull();
    expect(quietHoursGate.log.items).toEqual([]);
    expect(quietHoursGate.phase(monday(9))).toBe("holding");
    expect(quietHoursGate.peekSummary(monday(9))).toBeNull();
  });

  it("respects a caller-supplied window", () => {
    expect(quietHoursGate.phase(monday(23), WRAPPING_WINDOW)).toBe("silent");
    expect(quietHoursGate.mayInterrupt(monday(23), "routine", WRAPPING_WINDOW)).toBe(false);
    expect(quietHoursGate.mayInterrupt(monday(23), "life_safety", WRAPPING_WINDOW)).toBe(true);
  });
});

describe("the peek / commit / release handshake", () => {
  beforeEach(() => {
    quietHoursGate.reset();
  });

  function nightWithTwoItems(): void {
    quietHoursGate.defer(monday(2), item("o1", "needs_owner"));
    quietHoursGate.defer(monday(3), item("h1", "handled"));
    quietHoursGate.markOpened(monday(9).getTime());
  }

  it("REGRESSION: peek does not destroy the night — the log still holds its items", () => {
    // The old claim cleared the log and burned the once-per-night flag BEFORE
    // narration, so any speech failure erased the night permanently AND reported
    // the silence as "nothing happened overnight".
    nightWithTwoItems();
    const summary = quietHoursGate.peekSummary(monday(9));
    expect(summary?.headline).toBe("1 thing needs you, 1 was handled.");
    expect(quietHoursGate.log.items.map((entry) => entry.id)).toEqual(["o1", "h1"]);
    expect(quietHoursGate.summaryDeliveredForPeriodMs).toBeNull();
  });

  it("marks in-flight so the 900ms clock cannot start a second narration", () => {
    nightWithTwoItems();
    expect(quietHoursGate.peekSummary(monday(9))).not.toBeNull();
    expect(quietHoursGate.inFlightPeriodMs).toBe(quietPeriodStart(monday(9)));
    // The next tick of the interface clock, while audio is still playing.
    expect(quietHoursGate.peekSummary(monday(9, 0, 0, 900))).toBeNull();
    expect(quietHoursGate.peekSummary(monday(9, 0, 1, 800))).toBeNull();
    // Blocked by in-flight only — the night is untouched and undelivered.
    expect(quietHoursGate.log.items).toHaveLength(2);
    expect(quietHoursGate.summaryDeliveredForPeriodMs).toBeNull();
  });

  it("REGRESSION: release after a failed narration returns the SAME summary to the next peek", () => {
    nightWithTwoItems();
    const first = quietHoursGate.peekSummary(monday(9));
    expect(first).not.toBeNull();

    // The realtime session was not constructed yet, or the token request failed,
    // or there was no network at the moment he woke up.
    quietHoursGate.releaseSummary();
    expect(quietHoursGate.inFlightPeriodMs).toBeNull();

    const retry = quietHoursGate.peekSummary(monday(9, 0, 0, 900));
    expect(retry).not.toBeNull();
    expect(retry?.headline).toBe(first?.headline);
    expect(retry?.needs_owner.map((entry) => entry.id)).toEqual(["o1"]);
    expect(retry?.handled.map((entry) => entry.id)).toEqual(["h1"]);
  });

  it("retries indefinitely across repeated failures rather than reporting a silent night", () => {
    nightWithTwoItems();
    for (let attempt = 0; attempt < 5; attempt += 1) {
      expect(quietHoursGate.peekSummary(monday(9, attempt))?.needs_owner).toHaveLength(1);
      quietHoursGate.releaseSummary();
    }
    // Never once did it degrade into "Nothing overnight."
    expect(quietHoursGate.peekSummary(monday(9, 30))?.headline).toBe("1 thing needs you, 1 was handled.");
  });

  it("discards the night only once audio actually played", () => {
    nightWithTwoItems();
    expect(quietHoursGate.peekSummary(monday(9))).not.toBeNull();
    quietHoursGate.commitSummary(monday(9));

    expect(quietHoursGate.log.items).toEqual([]);
    expect(quietHoursGate.log.period_start_unix_ms).toBe(quietPeriodStart(monday(9)));
    expect(quietHoursGate.summaryDeliveredForPeriodMs).toBe(quietPeriodStart(monday(9)));
    expect(quietHoursGate.inFlightPeriodMs).toBeNull();
    expect(quietHoursGate.peekSummary(monday(9))).toBeNull();
    expect(quietHoursGate.peekSummary(monday(11))).toBeNull();
    expect(quietHoursGate.peekSummary(monday(23, 59))).toBeNull();
  });

  it("commits to the period that was offered, not the one the clock has reached", () => {
    // Speech takes real time. A brief that starts at 23:59:59 finishes on the
    // far side of midnight, and re-deriving the period from the commit clock
    // would stamp delivery onto the night that has only just begun — marking a
    // summary as given that was never assembled, and swallowing the following
    // morning's brief entirely.
    nightWithTwoItems();
    const offered = quietPeriodStart(monday(23, 59));
    expect(quietHoursGate.peekSummary(monday(23, 59))).not.toBeNull();

    // Audio lands a couple of seconds later, which is already Tuesday.
    const tuesdayJustAfterMidnight = new Date(monday(23, 59).getTime() + 2 * 60_000);
    quietHoursGate.commitSummary(tuesdayJustAfterMidnight);

    expect(quietHoursGate.summaryDeliveredForPeriodMs).toBe(offered);
    expect(quietHoursGate.inFlightPeriodMs).toBeNull();
  });

  it("does not resurrect the night when release is called after commit", () => {
    nightWithTwoItems();
    expect(quietHoursGate.peekSummary(monday(9))).not.toBeNull();
    quietHoursGate.commitSummary(monday(9));
    quietHoursGate.releaseSummary();
    expect(quietHoursGate.peekSummary(monday(9))).toBeNull();
  });

  it("EMPTY NIGHT: peek returns null, marks delivered, and leaves nothing in flight", () => {
    // An empty night must still count as delivered or the clock asks forever,
    // but it must not look like a narration is under way.
    quietHoursGate.markOpened(monday(9).getTime());
    expect(quietHoursGate.peekSummary(monday(9))).toBeNull();
    expect(quietHoursGate.summaryDeliveredForPeriodMs).toBe(quietPeriodStart(monday(9)));
    expect(quietHoursGate.inFlightPeriodMs).toBeNull();
    expect(quietHoursGate.peekSummary(monday(9, 0, 0, 900))).toBeNull();
  });

  it("EMPTY NIGHT: a later defer in the same period cannot reopen a delivered night", () => {
    quietHoursGate.markOpened(monday(9).getTime());
    expect(quietHoursGate.peekSummary(monday(9))).toBeNull();
    quietHoursGate.defer(monday(10), item("late", "needs_owner"));
    expect(quietHoursGate.peekSummary(monday(10))).toBeNull();
    // Tomorrow is a fresh period and speaks normally.
    quietHoursGate.defer(tuesday(2), item("t1", "needs_owner"));
    quietHoursGate.markOpened(tuesday(9).getTime());
    expect(quietHoursGate.peekSummary(tuesday(9))?.needs_owner.map((entry) => entry.id)).toEqual(["t1"]);
  });

  it("does not let an in-flight narration from last night block tonight's", () => {
    quietHoursGate.defer(monday(2), item("m1", "needs_owner"));
    quietHoursGate.markOpened(monday(9).getTime());
    expect(quietHoursGate.peekSummary(monday(9))).not.toBeNull();
    // The app was killed mid-narration; nothing ever committed or released.
    quietHoursGate.defer(tuesday(2), item("t1", "needs_owner"));
    quietHoursGate.markOpened(tuesday(9).getTime());
    expect(quietHoursGate.peekSummary(tuesday(9))?.needs_owner.map((entry) => entry.id)).toEqual(["t1"]);
  });

  it("refuses to peek while the phase is holding, even mid-retry", () => {
    quietHoursGate.defer(tuesday(2), item("t1", "needs_owner"));
    expect(quietHoursGate.peekSummary(tuesday(3))).toBeNull();
    expect(quietHoursGate.peekSummary(tuesday(8, 0, 0, 0))).toBeNull();
    expect(quietHoursGate.inFlightPeriodMs).toBeNull();
    expect(quietHoursGate.summaryDeliveredForPeriodMs).toBeNull();
  });
});

describe("night watch", () => {
  beforeEach(() => {
    nightWatch.reset();
  });

  it("darkens exactly the clock window, override or not", () => {
    expect(isNightWatch(monday(2))).toBe(true);
    expect(isNightWatch(monday(0))).toBe(true);
    expect(isNightWatch(monday(7, 59))).toBe(true);
    expect(isNightWatch(monday(8))).toBe(false);
    expect(isNightWatch(monday(15))).toBe(false);
    // Flipping her voice back on does NOT turn the lights on: the theme is
    // the clock fact, the switch is the voice fact.
    nightWatch.flipVoice(monday(2));
    expect(nightWatch.isDark(monday(2))).toBe(true);
  });

  it("mutes her reply voice inside the window and only there", () => {
    expect(nightWatch.voiceMuted(monday(2))).toBe(true);
    expect(nightWatch.voiceMuted(monday(12))).toBe(false);
    expect(nightWatch.voiceMuted(monday(8))).toBe(false);
  });

  it("the switch gives her voice back for this night only", () => {
    expect(nightWatch.flipVoice(monday(1))).toBe(false);
    expect(nightWatch.voiceMuted(monday(2))).toBe(false);
    expect(nightWatch.voiceMuted(monday(7, 59))).toBe(false);
    // Tomorrow night starts muted again — the override expired with the
    // period it was flipped in.
    expect(nightWatch.voiceMuted(tuesday(2))).toBe(true);
  });

  it("flipping twice restores the mute", () => {
    expect(nightWatch.flipVoice(monday(1))).toBe(false);
    expect(nightWatch.flipVoice(monday(1, 30))).toBe(true);
    expect(nightWatch.voiceMuted(monday(2))).toBe(true);
  });
});
