import { describe, expect, it } from "vitest";
import {
  MAX_TIMELINE_ENTRIES,
  buildSchedulePresentationPlan,
  isSchedulePresentationIntent,
} from "./schedulePresentation";
import { APPROVED_SCENE_TYPES } from "./presentationTypes";
import type { MissionControlSnapshot } from "../types";
import type { ScheduleView, ScheduledJobView } from "../schedulingModel";

function schedule(overrides: Partial<ScheduleView> = {}): ScheduleView {
  return {
    schedule_id: "schedule-1",
    goal_id: "goal-1",
    title: "Morning health check",
    tool_id: "eevee.runtime.inspect",
    consequence: "safe",
    requires_approval: false,
    timezone: "Europe/Dublin",
    next_run_unix_ms: 5_000,
    enabled: true,
    cancelled: false,
    updated_at_unix_ms: 1_000,
    ...overrides,
  } as ScheduleView;
}

function job(overrides: Partial<ScheduledJobView> = {}): ScheduledJobView {
  return {
    job_id: "job-1",
    schedule_id: "schedule-1",
    goal_id: "goal-1",
    tool_id: "eevee.runtime.inspect",
    status: "queued",
    scheduled_for_unix_ms: 3_000,
    expires_at_unix_ms: 9_000,
    attempt_count: 0,
    evidence_count: 0,
    approval_required: false,
    blocker_code: null,
    updated_at_unix_ms: 1_000,
    ...overrides,
  } as ScheduledJobView;
}

function snapshot(
  schedules: ScheduleView[],
  jobs: ScheduledJobView[] = [],
): MissionControlSnapshot {
  return {
    snapshot_revision: 7,
    scheduling: {
      supervisor: {},
      schedules,
      jobs,
      notifications: [],
    },
  } as unknown as MissionControlSnapshot;
}

describe("isSchedulePresentationIntent", () => {
  it("recognises schedule-shaped questions", () => {
    for (const input of [
      "what's scheduled",
      "What's coming up?",
      "  show me my schedule  ",
      "what is next",
    ]) {
      expect(isSchedulePresentationIntent(input)).toBe(true);
    }
  });

  it("does not let arbitrary text steer the presentation surface", () => {
    for (const input of [
      "delete everything on my schedule",
      "what's the weather",
      "schedule a deploy for tomorrow",
      "",
    ]) {
      expect(isSchedulePresentationIntent(input)).toBe(false);
    }
  });
});

describe("buildSchedulePresentationPlan", () => {
  it("returns null rather than presenting an empty stage", () => {
    expect(buildSchedulePresentationPlan(null, 1_000)).toBeNull();
    expect(buildSchedulePresentationPlan(snapshot([]), 1_000)).toBeNull();
  });

  it("registers timeline as an approved scene type", () => {
    expect(APPROVED_SCENE_TYPES).toContain("timeline");
  });

  it("orders entries by time and puts unscheduled ones last", () => {
    const plan = buildSchedulePresentationPlan(
      snapshot([
        schedule({ schedule_id: "s-late", title: "Late", next_run_unix_ms: 8_000 }),
        schedule({
          schedule_id: "s-none",
          title: "No time",
          next_run_unix_ms: null,
        }),
        schedule({ schedule_id: "s-soon", title: "Soon", next_run_unix_ms: 2_000 }),
      ]),
      1_000,
    );

    const scene = plan?.scenes[0];
    expect(scene?.type).toBe("timeline");
    if (scene?.type !== "timeline") throw new Error("expected a timeline scene");
    expect(scene.data.entries.map((entry) => entry.label)).toEqual([
      "Soon",
      "Late",
      "No time",
    ]);
    expect(scene.data.entries.at(-1)?.atUnixMs).toBeNull();
  });

  it("omits cancelled schedules", () => {
    const plan = buildSchedulePresentationPlan(
      snapshot([
        schedule({ schedule_id: "s-live", title: "Live" }),
        schedule({ schedule_id: "s-dead", title: "Dead", cancelled: true }),
      ]),
      1_000,
    );

    const scene = plan?.scenes[0];
    if (scene?.type !== "timeline") throw new Error("expected a timeline scene");
    expect(scene.data.entries.map((entry) => entry.label)).toEqual(["Live"]);
  });

  it("carries the approval requirement through to the entry", () => {
    const plan = buildSchedulePresentationPlan(
      snapshot([
        schedule({ requires_approval: true, consequence: "external_side_effect" }),
      ]),
      1_000,
    );

    const scene = plan?.scenes[0];
    if (scene?.type !== "timeline") throw new Error("expected a timeline scene");
    expect(scene.data.entries[0].requiresApproval).toBe(true);
    expect(scene.data.entries[0].consequence).toContain("needs your approval");
    expect(plan?.narration[0].text).toContain("1 waiting on your approval");
  });

  it("surfaces a blocked job with its blocker rather than a clean status", () => {
    const plan = buildSchedulePresentationPlan(
      snapshot([], [job({ status: "blocked", blocker_code: "approval_expired" })]),
      1_000,
    );

    const scene = plan?.scenes[0];
    if (scene?.type !== "timeline") throw new Error("expected a timeline scene");
    expect(scene.data.entries[0].status).toBe("blocked");
    expect(scene.data.entries[0].consequence).toBe("blocked: approval expired");
  });

  it("binds every entry to a claim and a direct evidence record", () => {
    const plan = buildSchedulePresentationPlan(snapshot([schedule()]), 1_000);

    const scene = plan?.scenes[0];
    if (scene?.type !== "timeline") throw new Error("expected a timeline scene");
    const entry = scene.data.entries[0];
    const claim = plan?.claims.find((item) => item.id === entry.claimId);

    expect(claim).toBeDefined();
    expect(claim?.verification).toBe("confirmed");
    expect(plan?.evidence.map((item) => item.id)).toContain(
      claim?.evidenceIds[0],
    );
    expect(plan?.evidence[0].basis).toBe("direct");
    expect(plan?.evidence[0].source).toBe("eevee_runtime_scheduling");
  });

  it("bounds how many entries a timeline draws", () => {
    const schedules = Array.from({ length: MAX_TIMELINE_ENTRIES + 5 }, (_, index) =>
      schedule({
        schedule_id: `s-${index}`,
        title: `Item ${index}`,
        next_run_unix_ms: 1_000 + index,
      }),
    );

    const plan = buildSchedulePresentationPlan(snapshot(schedules), 500);

    const scene = plan?.scenes[0];
    if (scene?.type !== "timeline") throw new Error("expected a timeline scene");
    expect(scene.data.entries).toHaveLength(MAX_TIMELINE_ENTRIES);
    expect(plan?.claims).toHaveLength(MAX_TIMELINE_ENTRIES);
    expect(plan?.evidence).toHaveLength(MAX_TIMELINE_ENTRIES);
  });
});
