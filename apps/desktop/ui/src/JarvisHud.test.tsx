import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import JarvisHud from "./JarvisHud";
import type {
  AmbientHudSnapshot,
  AmbientInstrumentId,
  AmbientMarketInstrument,
  AmbientNewsItem,
} from "./ambientHud";
import type { MissionControlSnapshot } from "./types";

const NOW_MS = 1_753_500_000_000;

const NEWS_TITLES = [
  "Grid storage pilot clears regulatory review",
  "Port authority expands night freight window",
  "Regional chip fab reports record yield",
];

function instrument(
  id: AmbientInstrumentId,
  label: string,
  price: number,
  changePercent: number,
): AmbientMarketInstrument {
  return {
    instrument_id: id,
    label,
    source: "FIXTURE WIRE",
    currency: "USD",
    price,
    previous_close: price / (1 + changePercent / 100),
    change_percent: changePercent,
    series: [price * 0.99, price * 0.995, price * 1.002, price],
    series_start_unix_ms: NOW_MS - 6 * 3_600_000,
    series_end_unix_ms: NOW_MS - 60_000,
    fetched_at_unix_ms: NOW_MS - 30_000,
  };
}

function newsItem(title: string, index: number): AmbientNewsItem {
  return {
    title,
    summary: `${title} (fixture summary)`,
    source: "Fixture Newswire",
    published_at_unix_ms: NOW_MS - (index + 1) * 600_000,
    fetched_at_unix_ms: NOW_MS - 120_000,
    story_id: `fixture-${index}`,
  };
}

function ambientFixture(
  overrides: Partial<AmbientHudSnapshot> = {},
): AmbientHudSnapshot {
  return {
    revision: 7,
    generated_at_unix_ms: NOW_MS - 5_000,
    trust: "untrusted_external",
    market: {
      status: { state: "live" },
      instruments: [
        instrument("sp500", "S&P 500", 6123.5, 1.24),
        instrument("dow", "DOW JONES", 44210.1, 0.42),
        instrument("nasdaq", "NASDAQ", 20111.9, -0.87),
        instrument("btc_usd", "BTC / USD", 67750.2, -2.1),
      ],
    },
    news: {
      status: { state: "live" },
      items: NEWS_TITLES.map((title, index) => newsItem(title, index)),
    },
    media: {
      stream_url: "https://fixture.invalid/live/stream.m3u8",
      stream_label: "FIXTURE LIVE FEED",
      source: "FIXTURE BROADCAST",
    },
    ...overrides,
  };
}

function snapshotFixture(
  overrides: Partial<MissionControlSnapshot> = {},
): MissionControlSnapshot {
  return {
    runtime_status: "ready",
    kernel_status: "ready",
    event_system_status: "ready",
    pending_approvals: [],
    narration: [],
    scheduling: {
      supervisor: {
        status: "running",
        degraded: false,
        last_tick_at_unix_ms: NOW_MS - 1_000,
        next_wake_at_unix_ms: NOW_MS + 60_000,
        enabled_schedules: 1,
        queued_jobs: 0,
        awaiting_approval_jobs: 0,
        blocked_jobs: 0,
      },
      schedules: [
        {
          schedule_id: "sched-1",
          goal_id: "goal-1",
          title: "Nightly repo health sweep",
          tool_id: "repo_health",
          consequence: "safe",
          requires_approval: false,
          timezone: "America/New_York",
          next_run_unix_ms: NOW_MS + 3_600_000,
          enabled: true,
          cancelled: false,
          updated_at_unix_ms: NOW_MS - 3_600_000,
        },
      ],
      jobs: [],
      notifications: [],
    },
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

function render(
  props: Partial<Parameters<typeof JarvisHud>[0]> = {},
): string {
  return renderToStaticMarkup(
    <JarvisHud
      snapshot={snapshotFixture()}
      ambient={ambientFixture()}
      state="idle"
      connected
      recording={false}
      nowMs={NOW_MS}
      {...props}
    />,
  );
}

describe("JarvisHud", () => {
  it("keeps the staged News assembly contract on the entering HUD", () => {
    const markup = render({ entering: true });
    expect(markup).toContain("jarvis-hud");
    expect(markup).toContain("is-entering");
    expect(markup).toContain("hud-media-video");
  });

  it("renders the wordmark, cockpit chrome, and labelled HUD section", () => {
    const markup = render();
    expect(markup).toContain(">EEVEE<");
    // The ambient bezel glow is shell-level chrome (`.eevee-shell::after`,
    // HUD-VISUAL-SPEC.md "Ambient bezel") so it is not in this markup; the
    // tape and the two-column stage are what identify the cockpit here.
    expect(markup).toContain("hud-tape");
    expect(markup).toContain("hud-stage");
    expect(markup).toContain("hud-column-right");
    expect(markup).toContain('aria-label="Eevee ambient HUD"');
  });

  it("carries the presence reading on the orb's aria-label", () => {
    const markup = render({ state: "thinking" });
    expect(markup).toContain('role="status"');
    expect(markup).toContain(
      'aria-label="Eevee status: THINKING. Working it out"',
    );
  });

  it("is honest when ambient data is absent: no rows, explicit copy", () => {
    const markup = render({ ambient: null });
    expect(markup).toContain(
      "AMBIENT DATA OFFLINE — runtime bridge not connected",
    );
    expect(markup).toContain("ABSENT — no ambient data");
    expect(markup).not.toContain("hud-index-row");
    expect(markup).not.toContain("<polyline");
    expect(markup).not.toContain("<polygon");
  });

  it("renders the markets tape and the headlines list", () => {
    const markup = render();
    // Every instrument rides the tape, duplicated for the marquee loop.
    const tapeItems = (markup.match(/hud-tape-item/g) ?? []).length;
    expect(tapeItems).toBeGreaterThanOrEqual(2);
    expect(tapeItems % 2).toBe(0);
    // The quotes ride the tape; the data provider does not. This used to
    // assert the opposite — the owner asked for the attribution chip gone.
    expect(markup).not.toContain("FIXTURE WIRE");
    expect(markup).not.toContain("hud-tape-attribution");
    // US, not WORLD: the desks behind this panel are national now.
    expect(markup).toContain("TODAY_HEADLINES // US");
    expect(NEWS_TITLES.some((title) => markup.includes(title))).toBe(true);
    expect(markup).toContain("hud-headline-row");
    expect(markup).toContain("hud-gridlines");
  });

  it("is a screen and the headlines, and nothing else", () => {
    // The owner, 2026-08-07: "get rid of this chat thing and that stocks card
    // ... I want Today's Headlines taking up that entire empty space on the
    // right, and the leftover space on the bottom to be filled with a bigger
    // viewing screen."
    //
    // The chart card had been deleted once before and brought back under the
    // 1:1-with-the-reel direction, so this asserts its absence explicitly
    // rather than leaving the next reader to guess whether it is missing or
    // merely broken. The conversation is not lost — `ChatSurface` owns it, and
    // its own tests hold the guarantees this panel used to.
    const markup = render();
    expect(markup).not.toContain("hud-chart");
    expect(markup).not.toContain("INDICES // 1D");
    expect(markup).not.toContain("hud-console");
    // The two survivors, in their columns: the screen, then the headlines.
    expect(markup.indexOf("hud-cast")).toBeLessThan(markup.indexOf("hud-headlines"));
    expect(markup.indexOf("hud-headlines")).toBeLessThan(markup.indexOf("hud-tags"));
    // The tape stays. He pointed at the CARD; the ticker across the top is
    // where a news channel puts its quotes and he did not ask for it gone.
    expect(markup).toContain("hud-tape-item");
  });

  it("keeps the headlines on the live wire instead of a rundown's frozen copy", () => {
    // The staleness the owner reported was never a slow fetch. The panel
    // preferred `stories` — a snapshot taken when a rundown started and never
    // refreshed — so one rundown pinned four headlines for the session while
    // the feed behind them moved every five minutes.
    const markup = render({
      stories: [
        {
          rank: 1,
          title: "A headline from an hour ago",
          source: "Fixture Wire",
          published_at_unix_ms: 1,
          detail: null,
        },
      ] as never,
      topicLabel: null,
    });
    expect(markup).not.toContain("A headline from an hour ago");
    expect(NEWS_TITLES.some((title) => markup.includes(title))).toBe(true);
  });

  it("opts every interactive part of the news wall back into pointer events", async () => {
    // `.jarvis-hud` is `pointer-events: none` — the surface began as a display
    // wall and clicks are meant to fall through it to the shell — and that
    // INHERITS. A control added here renders perfectly, hovers nothing, and
    // swallows nothing: the owner, 2026-08-08, on a build that had shipped
    // clean: "I still can't click on the cards."
    //
    // It survived verification because `element.click()` fires the handler
    // directly and skips hit testing. So this asserts against the stylesheet
    // itself, which is the artifact that was actually wrong.
    // Off disk. Vitest turns a CSS import into a style module and does the
    // same to `?raw` and to `import.meta.glob` — both were tried and both
    // hand back an empty string, which would make this assertion pass forever
    // against nothing. Hence the length guard below as well: a test about a
    // file has to prove it read the file.
    const { readFileSync } = await import("node:fs");
    const css = readFileSync(new URL("./jarvisHud.css", import.meta.url), "utf8");
    expect(css.length, "jarvisHud.css did not load as text").toBeGreaterThan(1000);
    const rule = (selector: string) => {
      const at = css.indexOf(`${selector} {`);
      expect(at, `${selector} is missing from jarvisHud.css`).toBeGreaterThan(-1);
      return css.slice(at, css.indexOf("}", at));
    };

    for (const selector of [
      ".hud-headline-open",
      ".hud-reader-close",
      ".hud-reader-scroll",
      ".hud-reader-actions button",
    ]) {
      expect(rule(selector), selector).toContain("pointer-events: auto");
    }
    // And the reason they need it, so the next reader finds the cause here.
    expect(rule(".jarvis-hud")).toContain("pointer-events: none");
  });

  it("makes every headline clickable, link or no link", () => {
    // Owner, 2026-08-08, correcting the first version of this: "I don't want
    // it to open the browser, I want an interactive UI that shows me the
    // details on every card I click." A click no longer needs a URL to mean
    // something — the reader is built from the headline, the source and the
    // summary, all of which every wire story has.
    const ambient = ambientFixture();
    ambient.news.items = [
      { ...newsItem("A story with a real link", 0), article_url: "https://www.cbsnews.com/news/real/" },
      { ...newsItem("A story whose feed sent no link", 1) },
      { ...newsItem("A story with a hostile link", 2), article_url: "javascript:alert(1)" },
    ] as never;
    const markup = render({ ambient });

    expect((markup.match(/hud-headline-open/g) ?? []).length).toBe(3);
    expect((markup.match(/hud-headline-card/g) ?? []).length).toBe(3);
    // And a click no longer carries a URL anywhere near the markup.
    expect(markup).not.toContain("javascript:alert(1)");
  });

  it("opens a story into the right column and points the screen at its footage", () => {
    const ambient = ambientFixture();
    const story = {
      ...newsItem("Senate approves the funding bill", 0),
      article_url: "https://www.cbsnews.com/news/funding/",
      image_url: "https://fixture.invalid/story.jpg",
      body: "The measure passed 60-38 and funds the government into December.",
    };
    ambient.news.items = [story, newsItem("Another story", 1)] as never;
    const markup = render({ ambient, openStory: story as never });

    // The reader takes the headlines' column; the screen stays on the left.
    expect(markup).toContain("hud-reader");
    expect(markup).toContain("hud-cast");
    expect(markup).not.toContain("TODAY_HEADLINES");
    expect(markup).toContain("STORY // FIXTURE NEWSWIRE");
    // Its picture, expanded, and its text.
    expect(markup).toContain("hud-reader-shot");
    expect(markup).toContain("The measure passed 60-38");
    // The browser is the last rung now, behind a button, not what a click does.
    expect(markup).toContain("read the full story");
    expect(markup).toContain('title="https://www.cbsnews.com/news/funding/"');
  });

  it("says so when a desk filed a headline with no text at all", () => {
    const ambient = ambientFixture();
    const bare = { ...newsItem("A headline and nothing else", 0), summary: "" };
    ambient.news.items = [bare] as never;
    const markup = render({ ambient, openStory: bare as never });

    // Honest absence, not an empty panel that reads as a loading failure.
    expect(markup).toContain("filed this headline without a summary");
    expect(markup).not.toContain("read the full story");
  });

  it("still honours a topic rundown, which the general wire cannot reproduce", () => {
    const markup = render({
      stories: [
        {
          rank: 1,
          title: "Everything known about the fires",
          source: "Fixture Wire",
          published_at_unix_ms: 1,
          detail: null,
        },
      ] as never,
      topicLabel: "WILDFIRES",
    });
    expect(markup).toContain("TODAY_HEADLINES // WILDFIRES");
    expect(markup).toContain("Everything known about the fires");
  });

  it("carries state in the reel's bottom-corner tags with a working exit", () => {
    const markup = render({ onExit: () => undefined });
    expect(markup).toContain("[ standing by ]");
    expect(markup).toContain("[ mic:off ]");
    expect(markup).toContain("[ link:ok ]");
    expect(markup).toContain("[ &gt; exit ]");
  });

  it("omits its local orb when the App owns the persistent ring", () => {
    const markup = render({ showOrb: false });

    expect(markup).not.toContain("eevee-ring-circle");
    expect(markup).toContain('aria-label="Eevee ambient HUD"');
  });

  it("surfaces the stale reason instead of pretending data is live", () => {
    const markup = render({
      ambient: ambientFixture({
        market: {
          status: {
            state: "stale",
            last_success_unix_ms: NOW_MS - 1_800_000,
            reason: "quote feed timeout",
          },
          instruments: [instrument("sp500", "S&P 500", 6123.5, 1.24)],
        },
      }),
    });
    expect(markup).toContain("STALE");
    expect(markup).toContain("quote feed timeout");
  });

  it("classes market movement by direction", () => {
    const markup = render();
    expect(markup).toContain("dir-up");
    expect(markup).toContain("dir-down");
  });

  it("treats the live microphone as ground truth for listening", () => {
    const markup = render({ recording: true });
    expect(markup).toContain("is-listening");
  });
});
