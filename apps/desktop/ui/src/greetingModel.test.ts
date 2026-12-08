import { beforeEach, describe, expect, it } from "vitest";
import {
  acknowledgeFullOpeningBrief,
  acknowledgeOpeningJobs,
  acknowledgeOpeningMonitors,
  acknowledgeOpeningStories,
  changedOpeningMonitors,
  FULL_BRIEF_ABSENCE_MS,
  GREETING_COOLDOWN_MS,
  activationGreetingGate,
  localDayKey,
  quietAwareActivationGreetingGate,
  readOpeningReceipt,
  shouldGreetOnActivation,
  shouldDeliverFullBrief,
  unseenOpeningJobs,
  unseenPressingStories,
  writeOpeningReceipt,
} from "./greetingModel";
import { quietHoursGate } from "./quietHours";

describe("shouldGreetOnActivation", () => {
  it("greets the first activation", () => {
    expect(shouldGreetOnActivation(1_000, null)).toBe(true);
  });

  it("stays quiet inside the cooldown window", () => {
    expect(shouldGreetOnActivation(1_000 + GREETING_COOLDOWN_MS - 1, 1_000)).toBe(false);
  });

  it("greets again once the cooldown has fully elapsed", () => {
    expect(shouldGreetOnActivation(1_000 + GREETING_COOLDOWN_MS, 1_000)).toBe(true);
  });
});

describe("activationGreetingGate", () => {
  beforeEach(() => {
    activationGreetingGate.reset();
  });

  it("survives as process-wide state so a remount cannot re-greet", () => {
    expect(activationGreetingGate.shouldGreet(5_000)).toBe(true);
    activationGreetingGate.markGreeted(5_000);
    expect(activationGreetingGate.shouldGreet(6_000)).toBe(false);
    expect(activationGreetingGate.shouldGreet(5_000 + GREETING_COOLDOWN_MS)).toBe(true);
  });

  it("survives an app-process restart through its persisted receipt", () => {
    activationGreetingGate.markGreeted(5_000);
    activationGreetingGate.lastGreetingAtMs = null;
    expect(activationGreetingGate.shouldGreet(6_000)).toBe(false);
    expect(readOpeningReceipt().lastGreetingAtMs).toBe(5_000);
  });
});

describe("persistent opening receipt", () => {
  beforeEach(() => activationGreetingGate.reset());

  it("delivers one full daily brief, not another at 09:31 or after restart", () => {
    const at = (hour: number, minute: number) => new Date(2026, 7, 6, hour, minute).getTime();
    expect(shouldDeliverFullBrief(at(9, 0), readOpeningReceipt())).toBe(true);
    writeOpeningReceipt({
      ...readOpeningReceipt(),
      lastFullBriefAtMs: at(9, 0),
      fullBriefDay: localDayKey(at(9, 0)),
    });
    expect(shouldDeliverFullBrief(at(9, 31), readOpeningReceipt())).toBe(false);
    expect(shouldDeliverFullBrief(at(9, 32), readOpeningReceipt())).toBe(false);
    expect(
      shouldDeliverFullBrief(at(9, 0) + FULL_BRIEF_ABSENCE_MS, readOpeningReceipt()),
    ).toBe(true);
  });

  it("later openings contain only new jobs, changed monitors, and unseen news", () => {
    const receipt = {
      ...readOpeningReceipt(),
      lastOvernightFinishedAtMs: 100,
      monitorUpdates: { Meridian: "ready" },
      pressingStories: ["seen"],
    };
    expect(unseenOpeningJobs([
      { finished_at_unix_ms: 100, id: "old" },
      { finished_at_unix_ms: 101, id: "new" },
    ], receipt)).toEqual([{ finished_at_unix_ms: 101, id: "new" }]);
    expect(changedOpeningMonitors([
      { name: "Meridian", update: "ready" },
      { name: "RankForge", update: "one post failed" },
    ], receipt, false)).toEqual([
      { name: "RankForge", update: "one post failed" },
    ]);
    expect(unseenPressingStories(["seen", "new"], receipt)).toEqual(["new"]);
  });

  it("keeps every unsaid opening category due until that beat finishes", () => {
    const now = new Date(2026, 7, 6, 9, 0).getTime();
    const monitors = [{ name: "Meridian", update: "review ready" }];
    const jobs = [{ finished_at_unix_ms: 101, id: "job-101" }];
    const stories = ["pressing story"];

    // The greeting was the only beat that completed before a reload.
    activationGreetingGate.markGreeted(now);
    activationGreetingGate.lastGreetingAtMs = null;
    expect(activationGreetingGate.shouldGreet(now + 1)).toBe(false);
    expect(shouldDeliverFullBrief(now + 1, readOpeningReceipt())).toBe(true);
    expect(changedOpeningMonitors(monitors, readOpeningReceipt(), false)).toEqual(monitors);
    expect(unseenOpeningJobs(jobs, readOpeningReceipt())).toEqual(jobs);
    expect(unseenPressingStories(stories, readOpeningReceipt())).toEqual(stories);

    acknowledgeOpeningMonitors(monitors);
    expect(changedOpeningMonitors(monitors, readOpeningReceipt(), false)).toEqual([]);
    expect(unseenOpeningJobs(jobs, readOpeningReceipt())).toEqual(jobs);
    expect(unseenPressingStories(stories, readOpeningReceipt())).toEqual(stories);
    expect(shouldDeliverFullBrief(now + 1, readOpeningReceipt())).toBe(true);

    acknowledgeOpeningJobs(jobs);
    acknowledgeOpeningStories(stories);
    acknowledgeFullOpeningBrief(now);
    expect(unseenOpeningJobs(jobs, readOpeningReceipt())).toEqual([]);
    expect(unseenPressingStories(stories, readOpeningReceipt())).toEqual([]);
    expect(shouldDeliverFullBrief(now + 1, readOpeningReceipt())).toBe(false);
  });
});

describe("quietAwareActivationGreetingGate", () => {
  // Local-clock times, because the quiet window is a wall-clock fact.
  const at = (hour: number) => new Date(2026, 6, 27, hour, 0, 0).getTime();

  beforeEach(() => {
    activationGreetingGate.reset();
    quietHoursGate.reset();
  });

  it("stays quiet at 2am even though he summoned her himself", () => {
    quietHoursGate.markOpened(at(2));
    expect(quietAwareActivationGreetingGate.shouldGreet(at(2))).toBe(false);
  });

  it("stays quiet after eight until he has actually opened the app", () => {
    expect(quietAwareActivationGreetingGate.shouldGreet(at(9))).toBe(false);
    quietHoursGate.markOpened(at(9));
    expect(quietAwareActivationGreetingGate.shouldGreet(at(9))).toBe(true);
  });

  it("spends no cooldown on a greeting the night suppressed", () => {
    expect(quietAwareActivationGreetingGate.shouldGreet(at(3))).toBe(false);
    quietHoursGate.markOpened(at(10));
    // The first greeting he actually hears is still a first greeting.
    expect(quietAwareActivationGreetingGate.shouldGreet(at(10))).toBe(true);
    quietAwareActivationGreetingGate.markGreeted(at(10));
    expect(quietAwareActivationGreetingGate.shouldGreet(at(10))).toBe(false);
  });
});
