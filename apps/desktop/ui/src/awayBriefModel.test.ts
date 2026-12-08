import { describe, expect, it } from "vitest";
import {
  AWAY_THRESHOLD_MS,
  buildAwayBrief,
  describeAwayDuration,
  isAwayLongEnough,
} from "./awayBriefModel";
import type { AmbientHudSnapshot } from "./ambientHud";
import type { MissionControlSnapshot } from "./types";

const NOW = 1_800_000_000_000;

function snapshot(partial: Record<string, unknown>): MissionControlSnapshot {
  return {
    snapshot_revision: 1,
    goals: [],
    pending_approvals: [],
    ...partial,
  } as unknown as MissionControlSnapshot;
}

function ambientWithNews(items: unknown[]): AmbientHudSnapshot {
  return {
    revision: 1,
    generated_at_unix_ms: NOW,
    trust: "untrusted_external",
    market: { status: { state: "live" }, instruments: [] },
    news: { status: { state: "live" }, items },
    media: null,
  } as unknown as AmbientHudSnapshot;
}

describe("isAwayLongEnough", () => {
  it("treats a never-established presence as not an absence", () => {
    expect(isAwayLongEnough(NOW, null)).toBe(false);
  });

  it("ignores a gap below the threshold", () => {
    expect(isAwayLongEnough(NOW, NOW - AWAY_THRESHOLD_MS + 1)).toBe(false);
  });

  it("reports once the threshold is met exactly", () => {
    expect(isAwayLongEnough(NOW, NOW - AWAY_THRESHOLD_MS)).toBe(true);
  });

  it("refuses a last-present reading in the future", () => {
    expect(isAwayLongEnough(NOW, NOW + 60_000)).toBe(false);
  });
});

describe("describeAwayDuration", () => {
  it("avoids false precision on short gaps", () => {
    expect(describeAwayDuration(30_000)).toBe("under a minute");
  });

  it("uses singular minute wording", () => {
    expect(describeAwayDuration(60_000)).toBe("1 minute");
  });

  it("reports hours and minutes", () => {
    expect(describeAwayDuration(3 * 3_600_000 + 25 * 60_000)).toBe("3h 25m");
  });

  it("goes coarse past the long-absence boundary", () => {
    expect(describeAwayDuration(20 * 3_600_000)).toBe("over 20 hours");
  });
});

describe("buildAwayBrief", () => {
  it("is not briefable when the gap is too short", () => {
    const brief = buildAwayBrief({
      now_unix_ms: NOW,
      last_present_unix_ms: NOW - 1000,
      snapshot: null,
      ambient: null,
    });
    expect(brief.briefable).toBe(false);
    expect(brief.items).toHaveLength(0);
  });

  it("states the absence plainly when nothing was observed", () => {
    const brief = buildAwayBrief({
      now_unix_ms: NOW,
      last_present_unix_ms: NOW - 20 * 60_000,
      snapshot: snapshot({}),
      ambient: null,
    });
    expect(brief.briefable).toBe(true);
    expect(brief.items).toHaveLength(0);
    expect(brief.headline).toContain("Nothing was observed");
  });

  it("reports a goal completed during the gap", () => {
    const brief = buildAwayBrief({
      now_unix_ms: NOW,
      last_present_unix_ms: NOW - 30 * 60_000,
      snapshot: snapshot({
        goals: [
          {
            goal_id: "g1",
            objective: "Assemble the morning brief",
            status: "completed",
            completed_steps: [{ completed_at_unix_ms: NOW - 10 * 60_000 }],
            blockers: [],
            created_at_unix_ms: NOW - 40 * 60_000,
          },
        ],
      }),
      ambient: null,
    });
    expect(brief.items).toHaveLength(1);
    expect(brief.items[0].kind).toBe("goal_completed");
    expect(brief.items[0].needs_owner).toBe(false);
    expect(brief.items[0].trust).toBe("runtime_observed");
  });

  it("excludes work that finished before the owner left", () => {
    const brief = buildAwayBrief({
      now_unix_ms: NOW,
      last_present_unix_ms: NOW - 10 * 60_000,
      snapshot: snapshot({
        goals: [
          {
            goal_id: "old",
            objective: "Yesterday's job",
            status: "completed",
            completed_steps: [{ completed_at_unix_ms: NOW - 60 * 60_000 }],
            blockers: [],
            created_at_unix_ms: NOW - 90 * 60_000,
          },
        ],
      }),
      ambient: null,
    });
    expect(brief.items).toHaveLength(0);
  });

  it("puts anything needing the owner first, regardless of recency", () => {
    const brief = buildAwayBrief({
      now_unix_ms: NOW,
      last_present_unix_ms: NOW - 60 * 60_000,
      snapshot: snapshot({
        goals: [
          {
            goal_id: "done",
            objective: "Recent finished thing",
            status: "completed",
            completed_steps: [{ completed_at_unix_ms: NOW - 60_000 }],
            blockers: [],
            created_at_unix_ms: NOW - 50 * 60_000,
          },
        ],
        pending_approvals: [
          {
            id: "a1",
            actor: "RankForge",
            capability: "publish",
            scope: "buffer",
            reason: "queued post ready",
          },
        ],
      }),
      ambient: null,
    });
    expect(brief.items[0].kind).toBe("approval_waiting");
    expect(brief.attention_count).toBe(1);
    expect(brief.headline).toContain("1 waiting on you");
  });

  it("tags external headlines as untrusted and never as runtime fact", () => {
    const brief = buildAwayBrief({
      now_unix_ms: NOW,
      last_present_unix_ms: NOW - 60 * 60_000,
      snapshot: snapshot({}),
      ambient: ambientWithNews([
        {
          title: "Something happened",
          summary: "s",
          source: "BBC World",
          published_at_unix_ms: NOW - 20 * 60_000,
          fetched_at_unix_ms: NOW,
        },
      ]),
    });
    expect(brief.items).toHaveLength(1);
    expect(brief.items[0].trust).toBe("untrusted_external");
    expect(brief.items[0].source).toBe("BBC World");
    expect(brief.items[0].needs_owner).toBe(false);
  });

  it("drops news published outside the absence window", () => {
    const brief = buildAwayBrief({
      now_unix_ms: NOW,
      last_present_unix_ms: NOW - 10 * 60_000,
      snapshot: snapshot({}),
      ambient: ambientWithNews([
        {
          title: "Old news",
          summary: "s",
          source: "BBC World",
          published_at_unix_ms: NOW - 5 * 60 * 60_000,
          fetched_at_unix_ms: NOW,
        },
      ]),
    });
    expect(brief.items).toHaveLength(0);
  });

  it("ignores an offline news section entirely", () => {
    const ambient = {
      ...ambientWithNews([
        {
          title: "Should not appear",
          summary: "s",
          source: "BBC World",
          published_at_unix_ms: NOW - 20 * 60_000,
          fetched_at_unix_ms: NOW,
        },
      ]),
      news: {
        status: { state: "offline", reason: "no network" },
        items: [
          {
            title: "Should not appear",
            summary: "s",
            source: "BBC World",
            published_at_unix_ms: NOW - 20 * 60_000,
            fetched_at_unix_ms: NOW,
          },
        ],
      },
    } as unknown as AmbientHudSnapshot;
    const brief = buildAwayBrief({
      now_unix_ms: NOW,
      last_present_unix_ms: NOW - 60 * 60_000,
      snapshot: snapshot({}),
      ambient,
    });
    expect(brief.items).toHaveLength(0);
  });

  it("marks a blocked goal as needing the owner", () => {
    const brief = buildAwayBrief({
      now_unix_ms: NOW,
      last_present_unix_ms: NOW - 60 * 60_000,
      snapshot: snapshot({
        goals: [
          {
            goal_id: "b1",
            objective: "Publish the thing",
            status: "blocked",
            completed_steps: [{ completed_at_unix_ms: NOW - 30 * 60_000 }],
            blockers: [{ summary: "approval expired" }],
            created_at_unix_ms: NOW - 70 * 60_000,
          },
        ],
      }),
      ambient: null,
    });
    expect(brief.items[0].kind).toBe("goal_blocked");
    expect(brief.items[0].needs_owner).toBe(true);
    expect(brief.items[0].text).toContain("approval expired");
  });
});
