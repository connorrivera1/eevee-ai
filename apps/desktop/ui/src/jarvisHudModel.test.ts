import { describe, expect, it } from "vitest";
import { isBareNewsRequest } from "./coverageRequest";
import {
  breakingNewsLine,
  buildNewsNarrationSegments,
  buildRundownPrompt,
  parseRundownReply,
  detectBreakingNews,
  detectNewsChannel,
  detectNewsTopic,
  isLiveNewsIntent,
  isMediaScreenIntent,
  routeMediaScreenRequest,
  topStoriesFromItems,
  buildBriefingFeed,
  buildComingUp,
  buildMarketPanel,
  buildNewsTicker,
  buildTopStories,
  formatHudClock,
  freshestNewsItems,
  greetingForHour,
  isFollowUpUtterance,
  isMoreOnTopicIntent,
  isStoryLocationIntent,
  isNewsIntent,
} from "./jarvisHudModel";
import { buildAmbientHudFixture } from "./ambientHudFixture";
import type { AmbientHudSnapshot, AmbientNewsItem } from "./ambientHud";
import type { MissionControlSnapshot, NarrationView } from "./types";
import type {
  ScheduledJobView,
  ScheduleView,
  SchedulingView,
} from "./schedulingModel";

const NOW = 1_000_000;

function snapshot(
  overrides: Partial<MissionControlSnapshot> = {},
): MissionControlSnapshot {
  return {
    narration: [],
    scheduling: schedulingView(),
    system_status: {
      subsystems: [],
      healthy_count: 0,
      attention_count: 0,
      not_integrated_count: 0,
      unknown_count: 0,
    },
    ...overrides,
  } as unknown as MissionControlSnapshot;
}

function schedulingView(overrides: Partial<SchedulingView> = {}): SchedulingView {
  return {
    supervisor: {
      status: "healthy",
      degraded: false,
      last_tick_at_unix_ms: null,
      next_wake_at_unix_ms: null,
      enabled_schedules: 0,
      queued_jobs: 0,
      awaiting_approval_jobs: 0,
      blocked_jobs: 0,
    },
    schedules: [],
    jobs: [],
    notifications: [],
    ...overrides,
  };
}

function makeSchedule(overrides: Partial<ScheduleView>): ScheduleView {
  return {
    schedule_id: "sch-fixture",
    goal_id: "goal-1",
    title: "Fixture schedule",
    tool_id: "eevee.fixture",
    consequence: "read_only",
    requires_approval: false,
    timezone: "UTC",
    next_run_unix_ms: null,
    enabled: true,
    cancelled: false,
    updated_at_unix_ms: 0,
    ...overrides,
  };
}

function makeJob(overrides: Partial<ScheduledJobView>): ScheduledJobView {
  return {
    job_id: "job-fixture",
    schedule_id: "sch-fixture",
    goal_id: "goal-1",
    tool_id: "eevee.fixture",
    status: "queued",
    scheduled_for_unix_ms: 0,
    expires_at_unix_ms: 0,
    attempt_count: 0,
    evidence_count: 0,
    approval_required: false,
    blocker_code: null,
    updated_at_unix_ms: 0,
    ...overrides,
  };
}

function makeNarration(overrides: Partial<NarrationView>): NarrationView {
  return {
    narration_id: "n-fixture",
    goal_id: "goal-1",
    kind: "working",
    line: "Fixture narration line.",
    approval_gated: false,
    evidence_backed: false,
    active: false,
    at_unix_ms: 0,
    ...overrides,
  };
}

function marketWithChange(changePercent: number): AmbientHudSnapshot {
  const base = buildAmbientHudFixture();
  return buildAmbientHudFixture({
    market: {
      status: { state: "live" },
      instruments: [
        { ...base.market.instruments[0], change_percent: changePercent },
      ],
    },
  });
}

describe("buildMarketPanel", () => {
  it("reports absent with zero fabricated rows when ambient is missing", () => {
    const panel = buildMarketPanel(null);
    expect(panel.status).toEqual({ state: "absent" });
    expect(panel.rows).toHaveLength(0);
  });

  it("keeps rows and surfaces the stale status verbatim", () => {
    const ambient = buildAmbientHudFixture();
    ambient.market.status = {
      state: "stale",
      last_success_unix_ms: 123,
      reason: "provider timeout",
    };
    const panel = buildMarketPanel(ambient);
    expect(panel.status).toEqual({
      state: "stale",
      last_success_unix_ms: 123,
      reason: "provider timeout",
    });
    expect(panel.rows).toHaveLength(4);
  });

  it("formats prices with thousands separators and signed changes", () => {
    const panel = buildMarketPanel(buildAmbientHudFixture());
    const sp500 = panel.rows.find((row) => row.id === "sp500");
    const dow = panel.rows.find((row) => row.id === "dow");
    const btc = panel.rows.find((row) => row.id === "btc_usd");
    expect(sp500?.price).toBe("5,000.42");
    expect(sp500?.change).toBe("+0.42%");
    expect(sp500?.direction).toBe("up");
    expect(dow?.price).toBe("40,123.45");
    expect(dow?.change).toBe("−1.03%");
    expect(dow?.direction).toBe("down");
    expect(btc?.price).toBe("101,234.56");
  });

  it("treats |change| below 0.005 as flat with a neutral sign", () => {
    expect(buildMarketPanel(marketWithChange(0.004)).rows[0].direction).toBe("flat");
    expect(buildMarketPanel(marketWithChange(0.004)).rows[0].change).toBe("+0.00%");
    expect(buildMarketPanel(marketWithChange(-0.004)).rows[0].direction).toBe("flat");
    expect(buildMarketPanel(marketWithChange(-0.004)).rows[0].change).toBe("+0.00%");
    expect(buildMarketPanel(marketWithChange(0.005)).rows[0].direction).toBe("up");
    expect(buildMarketPanel(marketWithChange(-0.005)).rows[0].direction).toBe("down");
    expect(buildMarketPanel(marketWithChange(-0.005)).rows[0].change).toBe("−0.01%");
  });

  it("keeps the status and stays empty when nothing is tracked", () => {
    const empty = buildAmbientHudFixture({
      market: { status: { state: "offline", reason: "no feed" }, instruments: [] },
    });
    const panel = buildMarketPanel(empty);
    expect(panel.rows).toHaveLength(0);
    expect(panel.status).toEqual({ state: "offline", reason: "no feed" });
  });

  // The owner asked for the provider attribution off the HUD, and then for the
  // chart card itself gone ("get rid of this card at the top and let me
  // scroll", 2026-08-05). Neither field survives: the panel is the tape and
  // nothing else. `source` survives on each row as wire data nothing renders.
  it("carries neither a provider attribution nor a chart", () => {
    const panel = buildMarketPanel(buildAmbientHudFixture());
    expect(Object.keys(panel).sort()).toEqual(["rows", "status"]);
  });
});

describe("buildNewsTicker", () => {
  it("reports absent when ambient is missing", () => {
    expect(buildNewsTicker(null, NOW)).toEqual({
      current: null,
      status: { state: "absent" },
    });
  });

  it("cycles items deterministically on the dwell interval", () => {
    const ambient = buildAmbientHudFixture();
    const items = ambient.news.items;
    expect(buildNewsTicker(ambient, 0).current).toBe(items[0]);
    expect(buildNewsTicker(ambient, 7_999).current).toBe(items[0]);
    expect(buildNewsTicker(ambient, 8_000).current).toBe(items[1]);
    expect(buildNewsTicker(ambient, 16_000).current).toBe(items[2]);
    expect(buildNewsTicker(ambient, 24_000).current).toBe(items[0]);
    expect(buildNewsTicker(ambient, 2_000, 1_000).current).toBe(items[2]);
  });

  it("shows no item for an empty feed but keeps the section status", () => {
    const ambient = buildAmbientHudFixture({
      news: { status: { state: "stale", last_success_unix_ms: 9, reason: "rate limited" }, items: [] },
    });
    const ticker = buildNewsTicker(ambient, NOW);
    expect(ticker.current).toBeNull();
    expect(ticker.status).toEqual({
      state: "stale",
      last_success_unix_ms: 9,
      reason: "rate limited",
    });
  });
});

describe("buildComingUp", () => {
  const scheduling = schedulingView({
    schedules: [
      makeSchedule({
        schedule_id: "sch-brief",
        title: "Morning briefing",
        next_run_unix_ms: NOW + 3_000,
      }),
      makeSchedule({
        schedule_id: "sch-cancelled",
        title: "Cancelled sweep",
        cancelled: true,
        next_run_unix_ms: NOW + 500,
      }),
      makeSchedule({
        schedule_id: "sch-approve",
        title: "Deploy window",
        requires_approval: true,
        next_run_unix_ms: NOW + 5_000,
      }),
    ],
    jobs: [
      makeJob({
        job_id: "job-past",
        schedule_id: "sch-brief",
        scheduled_for_unix_ms: NOW - 100,
      }),
      makeJob({
        job_id: "job-soon",
        schedule_id: "sch-brief",
        scheduled_for_unix_ms: NOW + 1_000,
      }),
      makeJob({
        job_id: "job-approval",
        schedule_id: "sch-unknown",
        tool_id: "eevee.deploy",
        status: "awaiting_approval",
        scheduled_for_unix_ms: NOW + 2_000,
      }),
      makeJob({
        job_id: "job-done",
        schedule_id: "sch-brief",
        status: "completed",
        scheduled_for_unix_ms: NOW + 4_000,
      }),
    ],
  });

  it("returns nothing for empty inputs", () => {
    expect(buildComingUp(null, null, NOW)).toEqual([]);
    expect(buildComingUp(snapshot(), null, NOW)).toEqual([]);
  });

  it("orders future work soonest first, flags approvals, and caps at six", () => {
    const items = buildComingUp(snapshot({ scheduling }), buildAmbientHudFixture(), NOW);
    expect(items).toHaveLength(6);
    expect(items.slice(0, 4).map((item) => item.label)).toEqual([
      "Morning briefing",
      "eevee.deploy",
      "Morning briefing",
      "Deploy window",
    ]);
    expect(items.slice(0, 4).map((item) => item.at_unix_ms)).toEqual([
      NOW + 1_000,
      NOW + 2_000,
      NOW + 3_000,
      NOW + 5_000,
    ]);
    expect(items[0].flag).toBeUndefined();
    expect(items[1].flag).toBe("NEEDS APPROVAL");
    expect(items[3].flag).toBe("NEEDS APPROVAL");
    expect(items.slice(0, 4).every((item) => item.kind === "schedule")).toBe(true);
    // Past, cancelled, and completed entries never appear.
    expect(items.some((item) => item.label === "Cancelled sweep")).toBe(false);
    // Two headline slots remain under the cap, newest first.
    expect(items.slice(4).map((item) => item.kind)).toEqual(["headline", "headline"]);
    expect(items[4].label).toBe("Fixture probe reaches imaginary comet");
  });

  it("does not list a schedule occurrence its materialized job already covers", () => {
    const deduped = schedulingView({
      schedules: [
        makeSchedule({
          schedule_id: "sch-brief",
          title: "Morning briefing",
          next_run_unix_ms: NOW + 1_000,
        }),
      ],
      jobs: [
        makeJob({
          job_id: "job-soon",
          schedule_id: "sch-brief",
          scheduled_for_unix_ms: NOW + 1_000,
        }),
      ],
    });
    const items = buildComingUp(snapshot({ scheduling: deduped }), null, NOW);
    expect(items).toHaveLength(1);
    expect(items[0]).toEqual({
      at_unix_ms: NOW + 1_000,
      label: "Morning briefing",
      kind: "schedule",
    });
  });

  it("caps headlines at three when there is no scheduled work", () => {
    const items = buildComingUp(null, buildAmbientHudFixture(), NOW);
    expect(items).toHaveLength(3);
    expect(items.every((item) => item.kind === "headline")).toBe(true);
  });
});

describe("buildBriefingFeed", () => {
  const briefingSnapshot = snapshot({
    narration: [
      makeNarration({
        narration_id: "n-active",
        kind: "working",
        line: "Compiling the brief.",
        active: true,
        at_unix_ms: 5_000,
      }),
      makeNarration({
        narration_id: "n-blocked",
        kind: "blocked",
        line: "Blocked on credentials.",
        at_unix_ms: 4_000,
      }),
      makeNarration({
        narration_id: "n-done",
        kind: "completed",
        line: "Brief delivered.",
        evidence_backed: true,
        at_unix_ms: 6_000,
      }),
    ],
    system_status: {
      subsystems: [
        {
          id: "runtime",
          name: "Runtime",
          kind: "runtime",
          availability: { state: "healthy" },
        },
        {
          id: "plugin-bay",
          name: "Plugin Bay",
          kind: "plugin",
          availability: { state: "not_integrated", reason: "no plugins installed" },
        },
        {
          id: "voice",
          name: "Claude Voice",
          kind: "voice",
          availability: { state: "degraded", reason: "socket flapping" },
        },
      ],
      healthy_count: 1,
      attention_count: 1,
      not_integrated_count: 1,
      unknown_count: 0,
    },
  });
  const briefingAmbient = buildAmbientHudFixture({
    news: {
      status: { state: "live" },
      items: [
        {
          title: "Alpha event",
          summary: "Something fictional happened.",
          source: "Fixture Wire",
          published_at_unix_ms: 7_000,
          fetched_at_unix_ms: 7_500,
          story_id: "fixture-brief-1",
        },
        {
          title: "Beta event",
          summary: "  ",
          source: "Fixture Wire",
          published_at_unix_ms: 3_000,
          fetched_at_unix_ms: 7_500,
          story_id: "fixture-brief-2",
        },
      ],
    },
  });

  it("returns nothing for empty inputs", () => {
    expect(buildBriefingFeed(null, null)).toEqual([]);
  });

  it("merges narration, headlines, and unhealthy subsystems newest first", () => {
    const lines = buildBriefingFeed(briefingSnapshot, briefingAmbient);
    expect(lines.map((line) => line.id)).toEqual([
      "headline:7000:Alpha event",
      "narration:n-done",
      "narration:n-active",
      "narration:n-blocked",
      "headline:3000:Beta event",
      "system:voice",
    ]);
    expect(lines.map((line) => line.tone)).toEqual([
      "info",
      "info",
      "working",
      "attention",
      "info",
      "attention",
    ]);
    expect(lines[0].text).toBe("ALPHA EVENT — Something fictional happened.");
    expect(lines[4].text).toBe("BETA EVENT");
    expect(lines[5].text).toBe("Claude Voice: socket flapping");
    expect(lines[5].kind).toBe("system");
    // Healthy and not_integrated subsystems never generate attention lines.
    expect(lines.some((line) => line.id === "system:runtime")).toBe(false);
    expect(lines.some((line) => line.id === "system:plugin-bay")).toBe(false);
  });

  it("caps the merged feed", () => {
    const lines = buildBriefingFeed(briefingSnapshot, briefingAmbient, 2);
    expect(lines.map((line) => line.id)).toEqual([
      "headline:7000:Alpha event",
      "narration:n-done",
    ]);
  });
});

describe("greetingForHour", () => {
  it("switches exactly on the documented boundaries", () => {
    expect(greetingForHour(4)).toBe("GOOD EVENING");
    expect(greetingForHour(5)).toBe("GOOD MORNING");
    expect(greetingForHour(11)).toBe("GOOD MORNING");
    expect(greetingForHour(12)).toBe("GOOD AFTERNOON");
    expect(greetingForHour(16)).toBe("GOOD AFTERNOON");
    expect(greetingForHour(17)).toBe("GOOD EVENING");
    expect(greetingForHour(0)).toBe("GOOD EVENING");
    expect(greetingForHour(23)).toBe("GOOD EVENING");
  });
});

describe("formatHudClock", () => {
  it("renders a zero-padded 24h local clock", () => {
    const afterMidnight = new Date(2026, 0, 5, 0, 5).getTime();
    expect(formatHudClock(afterMidnight)).toBe("00:05");
    const evening = new Date(2026, 0, 5, 21, 42).getTime();
    expect(formatHudClock(evening)).toBe("21:42");
  });
});

describe("buildTopStories", () => {
  it("takes the three lead stories verbatim from the feed", () => {
    const ambient = buildAmbientHudFixture();
    const stories = buildTopStories(ambient);
    expect(stories).toHaveLength(Math.min(3, ambient.news.items.length));
    expect(stories[0]).toMatchObject({
      rank: 1,
      title: ambient.news.items[0].title,
      summary: ambient.news.items[0].summary,
      source: ambient.news.items[0].source,
    });
  });

  it("reports nothing rather than inventing stories without a feed", () => {
    expect(buildTopStories(null)).toEqual([]);
  });

  it("leads with the newest story even when the feed does not", () => {
    // The owner, 2026-08-04: "I always need the most up to date top three
    // headlines." The provider concatenates its rungs, so feed order is the
    // order the fetches finished in — a fresher story filed underneath an
    // earlier rung never reached the panel.
    const ambient = buildAmbientHudFixture();
    const [first] = ambient.news.items;
    ambient.news.items = [
      ...ambient.news.items,
      {
        ...first,
        title: "Filed one minute ago and buried at the foot of the feed",
        story_id: "fixture-story-newest",
        published_at_unix_ms: first.published_at_unix_ms + 14 * 60_000,
      },
    ];
    const stories = buildTopStories(ambient);
    expect(stories[0].title).toBe(
      "Filed one minute ago and buried at the foot of the feed",
    );
    expect(stories.map((story) => story.published_at_unix_ms)).toEqual(
      [...stories.map((story) => story.published_at_unix_ms)].sort(
        (left, right) => right - left,
      ),
    );
  });
});

/** A wall-clock instant, unlike `NOW` — these cases subtract real hours. */
const FEED_NOW = 1_753_500_000_000;

describe("freshestNewsItems", () => {
  function item(
    title: string,
    minutesAgo: number,
  ): AmbientNewsItem {
    return {
      title,
      summary: "",
      source: "Fixture Wire",
      published_at_unix_ms: FEED_NOW - minutesAgo * 60_000,
      fetched_at_unix_ms: FEED_NOW,
      story_id: `${title}:${minutesAgo}`,
    };
  }

  it("orders by publication time, newest first", () => {
    const picked = freshestNewsItems(
      [item("Oldest", 90), item("Newest", 2), item("Middle", 30)],
      3,
    );
    expect(picked.map((entry) => entry.title)).toEqual([
      "Newest",
      "Middle",
      "Oldest",
    ]);
  });

  it("caps the list without padding it", () => {
    expect(freshestNewsItems([item("Only one", 5)], 3)).toHaveLength(1);
    expect(freshestNewsItems([], 3)).toEqual([]);
    expect(
      freshestNewsItems([item("A", 1), item("B", 2), item("C", 3), item("D", 4)], 3),
    ).toHaveLength(3);
  });

  it("does not let one story take two of the three slots", () => {
    // Aggregators hand the same headline back with a trailing source tag and
    // drifting punctuation, which is how a repeated story used to fill the
    // panel while genuinely different news went unshown.
    const picked = freshestNewsItems(
      [
        item("Port strike enters a second week", 5),
        item("Port strike enters a second week - Reuters", 4),
        item("PORT STRIKE ENTERS A SECOND WEEK!", 3),
        item("Chip fab reports record yield", 20),
      ],
      3,
    );
    expect(picked).toHaveLength(2);
    expect(picked[1].title).toBe("Chip fab reports record yield");
  });

  it("keeps the newest copy of a duplicated story", () => {
    const picked = freshestNewsItems(
      [item("Same story", 60), item("Same story.", 1)],
      3,
    );
    expect(picked).toHaveLength(1);
    expect(picked[0].published_at_unix_ms).toBe(FEED_NOW - 60_000);
  });

  it("ranks a story with no reported time below one that has one", () => {
    const undated = { ...item("No timestamp", 0), published_at_unix_ms: 0 };
    const picked = freshestNewsItems([undated, item("Two hours old", 120)], 3);
    expect(picked.map((entry) => entry.title)).toEqual([
      "Two hours old",
      "No timestamp",
    ]);
  });

  it("orders ties deterministically rather than by input order", () => {
    const forward = freshestNewsItems([item("Bravo", 5), item("Alpha", 5)], 3);
    const reversed = freshestNewsItems([item("Alpha", 5), item("Bravo", 5)], 3);
    expect(forward.map((entry) => entry.title)).toEqual(["Alpha", "Bravo"]);
    expect(reversed.map((entry) => entry.title)).toEqual(["Alpha", "Bravo"]);
  });

  it("drops an item whose title carries no words to identify it by", () => {
    expect(freshestNewsItems([item("   ---   ", 1)], 3)).toEqual([]);
  });
});

describe("topStoriesFromItems", () => {
  it("ranks a topic's stories by recency and dedupes them too", () => {
    const stories = topStoriesFromItems([
      {
        title: "Late filing",
        summary: "",
        source: "Wire",
        published_at_unix_ms: FEED_NOW - 60 * 60_000,
        fetched_at_unix_ms: FEED_NOW,
        story_id: "a",
      },
      {
        title: "Late filing — Wire",
        summary: "",
        source: "Wire",
        published_at_unix_ms: FEED_NOW - 59 * 60_000,
        fetched_at_unix_ms: FEED_NOW,
        story_id: "b",
      },
      {
        title: "Breaking right now",
        summary: "",
        source: "Wire",
        published_at_unix_ms: FEED_NOW - 60_000,
        fetched_at_unix_ms: FEED_NOW,
        story_id: "c",
      },
    ]);
    expect(stories.map((story) => story.title)).toEqual([
      "Breaking right now",
      "Late filing — Wire",
    ]);
    expect(stories.map((story) => story.rank)).toEqual([1, 2]);
  });
});

describe("isNewsIntent", () => {
  it("matches how the owner actually asks for the news", () => {
    for (const text of [
      "Give me the news briefing",
      "give me the news",
      "pull up the news",
      "show me the news",
      "what's the news",
      "what is the news today",
      "news",
      "News?",
      "any news?",
      "catch me up on the news",
      "what are the top stories",
      "top stories",
      "any headlines?",
      "what are today's headlines",
      "read me the headlines",
      "what's happening in the world",
      "what's going on in the world",
      "whats going on today",
      "anything happening today",
      "what's new",
      "put on the news",
      "tell me the news",
      "news briefing",
      "current events",
      "give me a news briefing please",
      "show me the world news",
    ]) {
      expect(isNewsIntent(text), text).toBe(true);
    }
  });

  it("stays out of the way when news is mentioned incidentally", () => {
    for (const text of [
      "tell me some good news about the project",
      "that's bad news",
      "newsletter draft",
      "check hacker news",
      "that's news to me",
      "what tools do you have",
      "book me a flight to Nashville",
      "what's scheduled",
      "",
      "how are you",
    ]) {
      expect(isNewsIntent(text), text).toBe(false);
    }
  });
});

describe("buildNewsNarrationSegments", () => {
  it("reads the exact headlines on screen, attributed to their newsroom", () => {
    const stories = buildTopStories(buildAmbientHudFixture());
    const segments = buildNewsNarrationSegments(stories);
    // With nothing composed, each story is its attributed headline plus its
    // newsroom summary — and nothing else. No lead-in, no handoff.
    expect(segments).toHaveLength(stories.length * 2);
    for (const story of stories) {
      const spoken = segments.find(
        (segment) => segment.id === `news-story-${story.rank}`,
      );
      expect(spoken?.text).toContain(story.title);
      expect(spoken?.text).toContain(story.source);
    }
  });

  // The owner reported the rundown sounding generic. Most of that was not the
  // model at all: these lines were hardcoded and spoken as their own audio
  // segments no matter what the engine produced.
  it("speaks no scripted scaffolding at all", () => {
    const stories = buildTopStories(buildAmbientHudFixture());
    const spoken = buildNewsNarrationSegments(stories)
      .map((segment) => segment.text)
      .join(" ")
      .toLowerCase();
    for (const filler of [
      "starting with",
      "next,",
      "and third,",
      "moving on",
      "next story",
      "that's the rundown",
      "i'll take them one at a time",
    ]) {
      expect(spoken, filler).not.toContain(filler);
    }
  });

  it("speaks Eevee's own line alone when the engine composed one", () => {
    const stories = buildTopStories(buildAmbientHudFixture());
    const composed = stories.map((s) => `Composed line for ${s.rank}`);
    const segments = buildNewsNarrationSegments(stories, "news", composed);

    // Exactly one segment per story: the composed line, unwrapped.
    expect(segments).toHaveLength(stories.length);
    for (const story of stories) {
      const spoken = segments.find(
        (segment) => segment.id === `news-story-${story.rank}`,
      );
      expect(spoken?.text).toBe(`Composed line for ${story.rank}.`);
    }
  });

  // The video-swap callback in App.tsx pulls the rank out of the segment id
  // with /-story-(\d+)/, so the scheme is load-bearing.
  it("keeps a rank-bearing segment id per story for the clip swap", () => {
    const stories = buildTopStories(buildAmbientHudFixture());
    for (const segments of [
      buildNewsNarrationSegments(stories),
      buildNewsNarrationSegments(stories, "news", stories.map(() => "Line.")),
    ]) {
      for (const story of stories) {
        const match = segments.some(
          (segment) => /-story-(\d+)/u.exec(segment.id)?.[1]
            === String(story.rank),
        );
        expect(match).toBe(true);
      }
    }
  });

  it("says the feed is down rather than inventing a rundown", () => {
    const segments = buildNewsNarrationSegments([]);
    expect(segments).toHaveLength(1);
    // The wording is factual and short on purpose — this is the one sentence
    // this path may hardcode, because it exists for the case where the feed
    // (and often the network behind the model) is down, so generation is not
    // available by construction. What matters is the honesty, not the words.
    expect(segments[0].text).toContain("feed is down");
    expect(segments[0].text).not.toContain("I don't");
  });
});

describe("isStoryLocationIntent", () => {
  it("recognises asking where the thing in play happened", () => {
    for (const text of [
      "where did this happen",
      "where did that happen?",
      "where is that",
      "where's it happening",
      "whereabouts",
      "show me where",
      "put that on the map",
      "map that",
      "where in the world is this",
      "where is all this coming from",
    ]) {
      expect(isStoryLocationIntent(text), text).toBe(true);
    }
  });

  it("leaves a named place to the ordinary map intent", () => {
    for (const text of [
      "map of London",
      "show me a map of Tokyo",
      "what's the news",
      "how bad is it",
    ]) {
      expect(isStoryLocationIntent(text), text).toBe(false);
    }
  });
});

describe("isMoreOnTopicIntent", () => {
  it("recognises asking to widen out on the subject in play", () => {
    for (const text of [
      "show me more",
      "more on that",
      "what else do you have",
      "any other clips",
      "pull up more coverage",
      "give me everything on that",
      "dig into it",
    ]) {
      expect(isMoreOnTopicIntent(text), text).toBe(true);
    }
  });

  it("does not fire on an ordinary follow-up question", () => {
    for (const text of [
      "how bad is that",
      "who reported it",
      "what's the news",
    ]) {
      expect(isMoreOnTopicIntent(text), text).toBe(false);
    }
  });
});

describe("isFollowUpUtterance", () => {
  // The bug: these all matched the deliberately-broad world question, so a
  // follow-up about the story Eevee had just read out tore the surface down
  // and rebuilt the same rundown — and never reached the conversational path
  // at all, so `active_topic` could not help.
  it("recognises a question about what is already on screen", () => {
    for (const text of [
      "what's going on with that?",
      "how bad is that actually",
      "what's happening with it now",
      "any updates on that",
      "tell me more about the second story",
      "who reported that",
      "why did they do it",
    ]) {
      expect(isFollowUpUtterance(text), text).toBe(true);
    }
  });

  it("never suppresses an explicit request to raise a surface", () => {
    // Asymmetric on purpose: a missed follow-up just repeats today's
    // behaviour, while a false positive would stop the news appearing when
    // the owner plainly asked for it.
    for (const text of [
      "show me the news",
      "pull up the news",
      "put on the news",
      "give me that news briefing",
      "show me more on that",
      "open the headlines",
    ]) {
      expect(isFollowUpUtterance(text), text).toBe(false);
    }
  });

  it("treats a fresh named subject as a new request", () => {
    for (const text of [
      "what's happening in the world",
      "any news about the Middle East",
      "what's the latest on the election",
      "catch me up on Bordeaux",
    ]) {
      expect(isFollowUpUtterance(text), text).toBe(false);
    }
  });
});

describe("detectNewsTopic pronoun rejection", () => {
  // "what's going on with that" used to extract the topic `"that"` and run a
  // live news search for the literal word.
  it("never returns a pronoun as a subject to search for", () => {
    for (const text of [
      "what's going on with that",
      "any updates on it",
      "what's happening with them",
      "tell me about that",
      "what's new with this",
    ]) {
      expect(detectNewsTopic(text), text).toBeNull();
    }
  });

  it("still extracts a real subject", () => {
    expect(detectNewsTopic("what's going on with the Middle East"))
      .toBe("Middle East");
    expect(detectNewsTopic("any updates on the election")).toBe("election");
  });
});

describe("detectNewsChannel", () => {
  it("names a channel only when the owner explicitly asks for one", () => {
    expect(detectNewsChannel("put on fox news")).toBe("Fox News");
    expect(detectNewsChannel("put on fox weather")).toBe("Fox Weather");
    expect(detectNewsChannel("switch to CBS")).toBe("CBS News");
    expect(detectNewsChannel("watch sky news")).toBe("Sky News");
    expect(detectNewsChannel("play al jazeera")).toBe("Al Jazeera");
    expect(detectNewsChannel("stream nbc news")).toBe("NBC News");
    expect(detectNewsChannel("pull up the news")).toBeNull();
    expect(detectNewsChannel("what's happening in the world")).toBeNull();
    expect(detectNewsChannel("fox news is loud")).toBeNull();
  });
});

describe("buildNewsNarrationSegments (explained, not one-liners)", () => {
  it("explains each story with its detail after the headline", () => {
    const stories = buildTopStories(buildAmbientHudFixture());
    const segments = buildNewsNarrationSegments(stories);
    for (const story of stories) {
      const title = segments.find((s) => s.id === `news-story-${story.rank}`);
      const detail = segments.find(
        (s) => s.id === `news-story-${story.rank}-detail`,
      );
      expect(title?.text).toContain(story.title);
      expect(title?.text).toContain(story.source);
      expect(detail?.text).toContain(story.summary.replace(/\.$/u, ""));
      // Explanation comes after the headline, and nothing follows it.
      expect(segments.indexOf(detail!)).toBeGreaterThan(
        segments.indexOf(title!),
      );
    }
  });
});

describe("detectBreakingNews", () => {
  const nowMs = 10_000_000;

  it("raises only a fresh, unseen story", () => {
    const ambient = buildAmbientHudFixture();
    ambient.news.items.forEach((item) => {
      item.published_at_unix_ms = nowMs - 2 * 60 * 60 * 1000;
    });
    ambient.news.items[0].published_at_unix_ms = nowMs - 60_000;
    const breaking = detectBreakingNews(ambient, new Set(), nowMs);
    expect(breaking?.title).toBe(ambient.news.items[0].title);
  });

  it("stays quiet for stories already shown", () => {
    const ambient = buildAmbientHudFixture();
    ambient.news.items.forEach((item) => {
      item.published_at_unix_ms = nowMs - 60_000;
    });
    const seen = new Set(ambient.news.items.map((item) => item.title));
    expect(detectBreakingNews(ambient, seen, nowMs)).toBeNull();
  });

  it("stays quiet for old items and offline feeds", () => {
    const ambient = buildAmbientHudFixture();
    ambient.news.items.forEach((item) => {
      item.published_at_unix_ms = nowMs - 2 * 60 * 60 * 1000;
    });
    expect(detectBreakingNews(ambient, new Set(), nowMs)).toBeNull();
    const offline = buildAmbientHudFixture({
      news: {
        status: { state: "offline", reason: "no feed" },
        items: ambient.news.items,
      },
    });
    expect(detectBreakingNews(offline, new Set(), nowMs)).toBeNull();
  });

  it("announces with the source named", () => {
    expect(
      breakingNewsLine({
        title: "Ceasefire announced",
        summary: "",
        source: "Fox News",
        published_at_unix_ms: 1,
      }),
    ).toBe("Breaking, from Fox News: Ceasefire announced.");
  });
});

describe("isLiveNewsIntent", () => {
  it("matches live-stream phrasing aimed at the news", () => {
    for (const text of [
      "pull up the live stream of current news",
      "pull up the live stream of the news",
      "news live stream",
      "stream the news",
      "put on the news",
      "live news coverage",
    ]) {
      expect(isLiveNewsIntent(text), text).toBe(true);
    }
  });

  it("ignores non-live news asks and non-news streams", () => {
    for (const text of [
      "give me the news briefing",
      "what's the news",
      "stream some music",
      "",
    ]) {
      expect(isLiveNewsIntent(text), text).toBe(false);
    }
  });
});

describe("isMediaScreenIntent", () => {
  it("recognises an explicit move to the broadcast wall", () => {
    for (const text of [
      // The owner's own sentence, verbatim.
      "Alright take me to the media screen and put on a live broadcast of the news",
      "take me to the media screen",
      "put it on the big screen",
      "switch over to the broadcast view",
      "open the video wall",
      "throw that up on the media wall",
      "go to the news screen",
      "bring me to the tv screen",
      "show me the media screen",
    ]) {
      expect(isMediaScreenIntent(text), text).toBe(true);
    }
  });

  // The whole point of the flag: a briefing must not land on the big screen
  // any more, so nothing that is merely *about* the news may claim it.
  it("leaves an ordinary briefing to the map", () => {
    for (const text of [
      "give me a news briefing",
      "what's the news",
      "catch me up on the headlines",
      "what's the latest on the Lakers",
      "show me a map of London",
      "any headlines?",
      "put on fox news",
      "pull up a live stream of the news",
      "where did that happen",
      "",
    ]) {
      expect(isMediaScreenIntent(text), text).toBe(false);
    }
  });

  // Both halves are required, and each one is doing work.
  it("needs a surface named and a move made, not one or the other", () => {
    // Named, but only asked about.
    expect(isMediaScreenIntent("what's on the big screen")).toBe(false);
    expect(isMediaScreenIntent("the media wall looks good")).toBe(false);
    // A move, but at a place rather than at a surface.
    expect(isMediaScreenIntent("switch over to Bordeaux")).toBe(false);
    expect(isMediaScreenIntent("take me to Tehran")).toBe(false);
  });
});

describe("routeMediaScreenRequest", () => {
  it("takes the owner's sentence to the wall with a live feed on it", () => {
    expect(
      routeMediaScreenRequest(
        "Alright take me to the media screen and put on a live broadcast of the news",
      ),
    ).toEqual({ channel: "live news" });
  });

  it("raises the wall with nothing tuned when nothing was named", () => {
    expect(routeMediaScreenRequest("take me to the media screen")).toEqual({
      channel: null,
    });
    expect(routeMediaScreenRequest("put it on the big screen")).toEqual({
      channel: null,
    });
  });

  it("honours a named network, surface named or not", () => {
    expect(routeMediaScreenRequest("put on Sky News")).toEqual({
      channel: "Sky News",
    });
    expect(
      routeMediaScreenRequest("throw Al Jazeera up on the media wall"),
    ).toEqual({ channel: "Al Jazeera" });
  });

  /*
   * A bare live-news ask no longer claims the wall, and this reverses an
   * earlier assertion on purpose.
   *
   * `isLiveNewsIntent`'s noun set contains "coverage", which is also in
   * `COVERAGE_NOUNS`. While this rung existed, the two detectors disagreed
   * over the same word and this one ran first, so "show me live coverage of
   * the protests in Seattle" tuned a generic stream onto the full-screen wall:
   * the map never opened, no widgets were gathered, and Seattle was never
   * mentioned again. The owner ruled that out — the wall is reached by asking
   * for it, and by nothing else.
   *
   * The wall still opens on an explicit surface noun or a named network; both
   * are covered by the tests above.
   */
  it("does not claim the wall for a bare live ask — that belongs to coverage", () => {
    expect(routeMediaScreenRequest("pull up a live stream of the news")).toBeNull();
    expect(
      routeMediaScreenRequest("show me live coverage of the protests in Seattle"),
    ).toBeNull();
    // But naming the surface still works, with no network named.
    expect(
      routeMediaScreenRequest("take me to the media screen and put on a live broadcast"),
    ).toEqual({ channel: "live news" });
  });

  /*
   * The inversion this whole route exists for (owner direction): a briefing
   * no longer lands on the big screen. Null here is what sends the request on
   * down the ladder to the rundown, which opens the map, flies to where the
   * lead story happened and hangs its coverage around it.
   */
  it("refuses every briefing-shaped ask, so it lands on the map instead", () => {
    for (const text of [
      "give me a news briefing",
      "what's the news",
      "what's the latest",
      "catch me up on the headlines",
      "any headlines?",
      "what's going on in the world",
      "top stories",
      "news about the Lakers",
      "what's happening in Iran?",
      "brief me on the wildfire situation",
      "",
    ]) {
      expect(routeMediaScreenRequest(text), text).toBeNull();
    }
  });

  it("leaves anything that is not about the news alone", () => {
    for (const text of [
      "show me a map of London",
      "where did that happen",
      "how far is that from the coast",
      "take me to Tehran",
    ]) {
      expect(routeMediaScreenRequest(text), text).toBeNull();
    }
  });

  // The spoken and typed ladders now share this one function precisely so
  // they cannot drift; the guarantee worth pinning is that every ask the
  // briefing path claims is one this route declined.
  it("never claims an utterance the briefing path also wants", () => {
    for (const text of [
      "give me the news briefing",
      "what's the latest news",
      "catch me up on the news",
    ]) {
      expect(isNewsIntent(text), text).toBe(true);
      expect(routeMediaScreenRequest(text), text).toBeNull();
    }
  });
});

describe("detectNewsTopic", () => {
  it("pulls the subject out of topic-shaped asks", () => {
    expect(detectNewsTopic("news about sports")).toBe("sports");
    expect(detectNewsTopic("what's the latest on the Lakers?")).toBe("Lakers");
    expect(detectNewsTopic("sports news")).toBe("sports");
    expect(detectNewsTopic("give me some AI news")).toBe("AI");
    expect(detectNewsTopic("headlines about the housing market")).toBe(
      "housing market",
    );
    // Natural phrasings that previously fell through to the general feed.
    expect(detectNewsTopic("what's going on with the Lakers")).toBe("Lakers");
    expect(detectNewsTopic("what's happening in Iran?")).toBe("Iran");
    expect(detectNewsTopic("any updates on the Seattle shooting")).toBe(
      "Seattle shooting",
    );
    expect(detectNewsTopic("catch me up on the trade war")).toBe("trade war");
    expect(detectNewsTopic("tell me about the Tesla story")).toBe("Tesla");
    expect(detectNewsTopic("brief me on the wildfire situation")).toBe(
      "wildfire situation",
    );
  });

  it("keeps general and channel asks out of the topic path", () => {
    for (const text of [
      "what's the news",
      "world news",
      "the news",
      "live news",
      "what's happening in the world",
      "what's going on today",
      "put on fox news",
      "switch to CBS news",
      "newsletter draft",
      "",
    ]) {
      expect(detectNewsTopic(text), text).toBeNull();
    }
  });
});

describe("topStoriesFromItems", () => {
  it("ranks and caps any headline list", () => {
    const items = buildAmbientHudFixture().news.items;
    const stories = topStoriesFromItems(items);
    expect(stories).toHaveLength(Math.min(3, items.length));
    expect(stories[0].rank).toBe(1);
    expect(stories[0].title).toBe(items[0].title);
  });
});

describe("news topics he actually asks for", () => {
  it("extracts a country asked about in his own phrasings", () => {
    // His report: "Even when i ask for news about the united states or other
    // things, still just gives me the same news briefing."
    //
    // Two things produced that. The bigger one was that the realtime voice path
    // never called the local command router at all, so none of this ran for
    // anything he SAID. The other is here: `in` was not among the prepositions,
    // so "what's the news in the united states" extracted nothing, fell through
    // to `isNewsIntent`, and raised the generic world rundown.
    for (const [text, expected] of [
      ["news about the united states", "united states"],
      ["what's the news in the united states", "united states"],
      ["the latest from ukraine", "ukraine"],
      ["headlines out of washington", "washington"],
      ["give me news on the united states", "united states"],
      ["united states news", "united states"],
      ["what's going on in the united states", "united states"],
    ] as const) {
      expect(detectNewsTopic(text)).toBe(expected);
    }
  });

  it("still treats a bare request as the rundown, not as a topic", () => {
    // The decision the app actually makes, both halves together:
    //   `isBareNewsRequest(text) ? null : detectNewsTopic(text)`
    //
    // Written this way on purpose. `detectNewsTopic("pull up the news")` alone
    // returns "pull up the" — the trailing `X news` pattern has no way to know
    // that "pull up the" is a verb phrase — and the bare check upstream is what
    // stops her searching for stories about it. Asserting the extractor in
    // isolation would either pass while the pairing was broken, or force a
    // change to a regex that is doing its job.
    const route = (text: string) => (isBareNewsRequest(text) ? null : detectNewsTopic(text));
    for (const bare of ["show me the news", "pull up the news", "what's the news"]) {
      expect(route(bare)).toBeNull();
    }
    expect(route("news about the united states")).toBe("united states");
  });
});

describe("the rundown's voice", () => {
  const stories = [
    { rank: 1, title: "Ceasefire talks stall", summary: "No party has signed.", source: "NPR", published_at_unix_ms: 3, image_url: undefined, article_url: undefined },
    { rank: 2, title: "Oil slides on Hormuz news", summary: "Brent fell 4%.", source: "Fox News", published_at_unix_ms: 2, image_url: undefined, article_url: undefined },
  ];

  it("asks for the shape the owner's reference rundown actually has", () => {
    // He sent a JARVIS rundown he wanted hers to sound like. It opens with a
    // greeting and the date, runs the stories as one monologue, and closes on
    // a wry summary — and the prompt as written forbade all three. These
    // assertions are the corrections, so a later tidy-up cannot quietly
    // reinstate "no preamble, no sign-off".
    const prompt = buildRundownPrompt(stories, null);

    expect(prompt).toContain("OPEN:");
    expect(prompt).toContain("CLOSE:");
    expect(prompt).toContain("monologue, not a list");
    expect(prompt).not.toContain("no preamble, no sign-off");
    // "meanwhile" was on the banned-transitions list and is twice in his
    // reference, used as a real hinge. The ban is on EMPTY transitions now.
    expect(prompt).toContain("EMPTY transitions");
    expect(prompt).toContain("Meanwhile, in the South China Sea");
  });

  it("keeps every accuracy constraint the humour must not buy", () => {
    const prompt = buildRundownPrompt(stories, null);

    expect(prompt).toContain("Any fact not present in the material above");
    expect(prompt).toContain("summarising what you were given");
    expect(prompt).toContain("The joke rides ON the fact");
    // The one place the wit is not welcome, stated rather than left to taste.
    expect(prompt).toContain("somebody's death");
  });

  it("splits a framed reply into its open, its stories and its close", () => {
    const parsed = parseRundownReply(
      [
        "OPEN: Pulling up the news. Happy Friday, Boss — the world is still auditioning.",
        "1. Nobody has signed the ceasefire, which is becoming its defining feature.",
        "2. Brent is off four percent on Hormuz, excellent news for gas station owners.",
        "CLOSE: Another thrilling day on earth.",
      ].join("\n"),
      2,
    );

    expect(parsed?.open).toBe(
      "Pulling up the news. Happy Friday, Boss — the world is still auditioning.",
    );
    expect(parsed?.stories).toHaveLength(2);
    expect(parsed?.stories[1]).toContain("gas station owners");
    expect(parsed?.close).toBe("Another thrilling day on earth.");
  });

  it("still reads a reply that ignored the framing", () => {
    // Losing a whole rundown over a missing "OPEN:" would trade the feature
    // for the flourish.
    const parsed = parseRundownReply("Nobody signed.\nBrent is off four percent.", 2);

    expect(parsed?.open).toBeNull();
    expect(parsed?.close).toBeNull();
    expect(parsed?.stories).toHaveLength(2);
  });

  it("refuses a reply that does not cover every story", () => {
    expect(parseRundownReply("OPEN: Here we go.\n1. Only one line.", 2)).toBeNull();
  });

  it("speaks the framing as its own segments, outside the story track", () => {
    const segments = buildNewsNarrationSegments(
      stories,
      "news",
      ["Nobody signed.", "Brent is off four percent."],
      { open: "Pulling up the news", close: "Another thrilling day on earth" },
    );

    expect(segments[0].id).toBe("news-open");
    expect(segments.at(-1)!.id).toBe("news-close");
    // No `-story-N` in the framing ids: the callback that moves the wall must
    // not fire on them, so the opener talks over whatever is already up and
    // the closer holds the last story.
    expect(segments[0].id).not.toMatch(/-story-/u);
    expect(segments.at(-1)!.id).not.toMatch(/-story-/u);
    // Punctuated on the way out, since these are spoken.
    expect(segments[0].text).toBe("Pulling up the news.");
  });

  it("starts and ends on its stories when generation gave no framing", () => {
    const segments = buildNewsNarrationSegments(stories, "news", ["A.", "B."]);

    expect(segments).toHaveLength(2);
    expect(segments[0].id).toContain("-story-1");
  });
});
