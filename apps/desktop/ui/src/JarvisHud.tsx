import { useMemo, useState } from "react";
import type {
  AmbientHudSnapshot,
  AmbientNewsItem,
  ChannelStream,
  StoryVideo,
  StoryVideoHealth,
} from "./ambientHud";
import AwayBrief from "./AwayBrief";
import HudDock from "./HudDock";
import HudVideo from "./HudVideo";
import EeveeRing from "./EeveeRing";
import type { AwayBrief as AwayBriefView } from "./awayBriefModel";
import type { DockItem, DockItemId } from "./hudDockModel";
import {
  buildMarketPanel,
  buildNewsTicker,
  buildTopStories,
  formatHudClock,
  freshestNewsItems,
  type BreakingNews,
  type MarketPanelView,
  type TopStoryView,
} from "./jarvisHudModel";
import { isOpenableArticleUrl } from "./openArticle";
import { resolvePresence, type PresenceReading } from "./presenceModel";
import type { MissionControlSnapshot, EeveeVisualState } from "./types";
import "./jarvisHud.css";
import "./hudFeatures.css";

interface JarvisHudProps {
  snapshot: MissionControlSnapshot | null;
  ambient: AmbientHudSnapshot | null;
  state: EeveeVisualState;
  connected: boolean;
  recording: boolean;
  nowMs: number;
  /** Drives the staggered entrance (`.jarvis-hud.is-entering`). */
  entering?: boolean;
  /** Plays the exit animation while the previous view returns. */
  leaving?: boolean;
  /** Footage found for the current headline; played muted and inert. */
  storyVideo?: StoryVideo | null;
  /** Headline the footage belongs to. */
  storyHeadline?: string | null;
  /** Whether the local footage resolver is installed and runnable. */
  storyVideoHealth?: StoryVideoHealth | null;
  /** A live channel the owner asked for, once resolved. */
  channelStream?: ChannelStream | null;
  /** The channel name while its stream is being resolved. */
  channelPending?: string | null;
  /** The rundown on screen — a topic's stories, or null for the general feed. */
  stories?: TopStoryView[] | null;
  topicLabel?: string | null;
  /** The story Eevee is explaining right now. */
  activeStory?: TopStoryView | null;
  /** A story that broke during the session. */
  breaking?: BreakingNews | null;
  /**
   * The line Eevee is narrating, when she is speaking.
   *
   * Nothing on this surface prints it any more — the transcript that did is
   * gone from here and lives in the Chat tab. Kept on the interface because
   * the caller passes it and because what she is saying is a legitimate input
   * for a news wall to have; drop it when something here actually wants it not
   * to exist, rather than because this pass happened to orphan it.
   */
  narrationLine?: string | null;
  /** Dismisses the news surface — rendered as the reel's "[ > exit ]" tag. */
  onExit?: () => void;
  /**
   * The headline he has opened, if any. Its presence is what turns the left
   * half of the wall from the live broadcast into the story.
   */
  openStory?: AmbientNewsItem | null;
  /** A card was clicked. Absent means the cards are not clickable, which is
   *  the correct standalone-render behaviour rather than a broken one. */
  onSelectStory?: (story: AmbientNewsItem) => void;
  /** The reader was dismissed; the broadcast comes back. */
  onCloseStory?: () => void;
  /** The last rung: hand the article to his real browser. */
  onOpenStoryExternally?: (url: string) => void;
  /**
   * Return brief for an absence the presence layer observed. Optional so the
   * HUD renders identically wherever the caller has not wired it yet.
   */
  awayBrief?: AwayBriefView | null;
  /** Widget dock along the bottom edge; an empty list renders nothing. */
  dock?: DockItem[];
  onSelectWidget?: (id: DockItemId) => void;
  /** Whether the microphone is off. Drives the orb's muted appearance. */
  muted?: boolean;
  /** Clicking the orb turns the microphone off, or back on. */
  onToggleMute?: () => void;
  /** App owns one persistent shell ring; standalone renders keep this true. */
  showOrb?: boolean;
}

/* `DIRECTION_GLYPH` (▲ ▼ –) belonged to the chart card's delta and went with
   it. It stays retired even now the card is back (2026-08-06): the reference's
   own delta is "+7.27%" and nothing else — no arrow (dash_chart.jpg, panel
   top-right). Direction is said in colour, on the tape and on the card. */

const STATE_CAPTION: Record<string, string> = {
  listening: "listening",
  thinking: "thinking",
  speaking: "speaking",
  executing: "working",
  waiting_for_approval: "needs you",
  blocked: "blocked",
  error: "fault",
  idle: "standing by",
};

/** Deterministic 0–1 sequence, so decoration never re-scatters on re-render. */
function seededSequence(count: number, seed = 42): number[] {
  let state = seed;
  const out: number[] = [];
  for (let index = 0; index < count; index += 1) {
    state = (state * 1103515245 + 12345) & 0x7fffffff;
    out.push(state / 0x7fffffff);
  }
  return out;
}

/**
 * Honest-absence copy for a section with no live data. Deliberately loose on
 * the parameter type so it accepts the model's tagged statuses without
 * re-declaring their union here.
 */
function statusNotice(
  status: { state: string; reason?: string },
  subject: string,
): string | null {
  switch (status.state) {
    case "live":
      return null;
    case "stale":
      return `${subject} STALE — ${status.reason ?? "no reason reported"}`;
    case "offline":
      return `${subject} OFFLINE — ${status.reason ?? "no reason reported"}`;
    default:
      return `${subject} ABSENT — no ambient data`;
  }
}

/* ═══════════════════════════════════════════════════════════ market tape */

function MarketTape({ panel }: { panel: MarketPanelView }) {
  const notice = statusNotice(panel.status, "MARKETS");
  if (panel.rows.length === 0) {
    return (
      <div className="hud-tape" role="marquee" aria-label="Markets tape">
        <span className="hud-tape-empty">
          {notice ?? "MARKETS ABSENT — no ambient data"}
        </span>
      </div>
    );
  }
  const run = (
    <>
      {notice !== null && <span className="hud-tape-notice">{notice}</span>}
      {panel.rows.map((row) => (
        <span key={row.id} className={`hud-tape-item dir-${row.direction}`}>
          {row.label}
          <b className="hud-tape-price">{row.price}</b>
          <span className="hud-tape-change">{row.change}</span>
        </span>
      ))}
      {/* No provider attribution rides the tape. It used to close every run
          with "YAHOO FINANCE · COINBASE"; the owner asked for it gone. */}
    </>
  );
  return (
    <div className="hud-tape" role="marquee" aria-label="Markets tape">
      <div className="hud-tape-track">
        <div className="hud-tape-run">{run}</div>
        <div className="hud-tape-run" aria-hidden="true">
          {run}
        </div>
      </div>
    </div>
  );
}

/* ══════════════════════════════════════════════════════════════ video pane */

function BroadcastPane({
  ambient,
  channelStream,
  channelPending,
  storyVideo,
  storyHeadline,
  storyVideoHealth,
  preferStoryFootage = false,
}: {
  ambient: AmbientHudSnapshot | null;
  channelStream: ChannelStream | null;
  channelPending: string | null;
  storyVideo: StoryVideo | null;
  storyHeadline: string | null;
  storyVideoHealth: StoryVideoHealth | null;
  /**
   * He opened a story, so its footage outranks the standing live channel.
   *
   * The default order puts the live stream first — "the media player should
   * always show a current live stream of FOX News or CBS news" — and that is
   * still what an untouched news wall does. Clicking a card is the explicit
   * act that overrides it: he asked for a specific story, and a live anchor
   * talking about something else is not an answer to that.
   */
  preferStoryFootage?: boolean;
}) {
  // Keyed by URL so a new stream from a later snapshot gets a fresh attempt.
  const [failedUrl, setFailedUrl] = useState<string | null>(null);
  const [failedStoryUrl, setFailedStoryUrl] = useState<string | null>(null);
  const [failedChannelUrl, setFailedChannelUrl] = useState<string | null>(null);
  const media = ambient?.media ?? null;
  const newsStatus = buildNewsTicker(ambient, 0).status;
  const newsNotice = statusNotice(newsStatus, "NEWS");
  const stars = useMemo(() => seededSequence(330, 1_337), []);

  // Pane priority: a channel the owner asked for by name, then the standing
  // live news stream, then footage for the story being explained. A URL that
  // failed to play drops to the next rung rather than showing a broken player.
  //
  // The live stream moved ABOVE the story clip on 2026-08-07 — "the media
  // player should always show a current live stream of FOX News or CBS news".
  // It used to sit last, so a rundown replaced live television with a silent
  // looping clip matched to whichever headline she was on, and the pane spent
  // most of its life showing archive footage. The clip rung is kept, below,
  // for the case the live stream will not play: some footage of the story
  // beats a standby card.
  const channelUrl =
    channelStream !== null && channelStream.stream_url !== failedChannelUrl
      ? channelStream.stream_url
      : null;
  const resolved = storyVideo?.stream_url ?? null;
  const storyFootageWins =
    preferStoryFootage && resolved !== null && resolved !== failedStoryUrl;
  const showAmbientVideo =
    channelUrl === null
    && !storyFootageWins
    && channelPending === null
    && media !== null
    && failedUrl !== media.stream_url;
  const storyStreamUrl =
    channelUrl === null
    && (storyFootageWins || !showAmbientVideo)
    && resolved !== null
    && resolved !== failedStoryUrl
      ? resolved
      : null;
  const streamOnPane =
    channelUrl !== null || storyStreamUrl !== null || showAmbientVideo;

  // Two different failures, two different sentences. `available === false` is
  // a dependency problem the owner can fix; a headline with no clip is just a
  // headline with no clip.
  const resolverDown = storyVideoHealth !== null && !storyVideoHealth.available;
  const standbyTitle = resolverDown
    ? "VIDEO SOURCING UNAVAILABLE"
    : storyHeadline !== null && storyHeadline !== ""
      ? `NO FOOTAGE MATCHED — ${storyHeadline}`
      : "NO STREAM ON THE PANE";

  return (
    <section className="hud-cast" aria-label="Broadcast">
      {/*
        The set is always dressed and always underneath: footage paints over
        it when a stream is playing, so the pane is never a black void while
        one is resolving, failing, or absent. The feed's own graphics carry
        network marks and chyrons — the chrome adds nothing over the film
        (reel frame 7).
      */}
      <div className="hud-starfield" aria-hidden="true">
        {Array.from({ length: 110 }, (_, index) => {
          const size = (stars[index * 3] * 1.6 + 0.5).toFixed(2);
          return (
            <span
              key={index}
              className="hud-star"
              style={{
                left: `${(stars[index * 3 + 1] * 100).toFixed(2)}%`,
                top: `${(stars[index * 3 + 2] * 100).toFixed(2)}%`,
                width: `${size}px`,
                height: `${size}px`,
                opacity: 0.15 + stars[index * 3] * 0.55,
                animationDelay: `${(stars[index * 3 + 1] * 4).toFixed(2)}s`,
              }}
            />
          );
        })}
      </div>
      <div className="hud-beam" aria-hidden="true" />
      <div className="hud-planet-glow" aria-hidden="true" />
      <div className="hud-planet" aria-hidden="true" />

      {/* One player for the whole product: the same component the floating
          widgets use, so a clip in a mini panel is literally the same player
          as the one on this pane rather than a copy that drifts from it. */}
      {channelUrl !== null && channelStream !== null ? (
        <HudVideo
          src={channelUrl}
          audible
          onError={() => setFailedChannelUrl(channelUrl)}
        />
      ) : storyFootageWins && storyStreamUrl !== null ? (
        <HudVideo
          src={storyStreamUrl}
          loop
          onError={() => setFailedStoryUrl(storyStreamUrl)}
        />
      ) : showAmbientVideo ? (
        <HudVideo
          src={media.stream_url}
          onError={() => setFailedUrl(media.stream_url)}
        />
      ) : storyStreamUrl !== null ? (
        <HudVideo
          src={storyStreamUrl}
          loop
          onError={() => setFailedStoryUrl(storyStreamUrl)}
        />
      ) : null}

      {!streamOnPane && (
        <div className="hud-standby">
          <p className="hud-standby-title">
            {channelPending !== null
              ? `TUNING ${channelPending}…`
              : ambient === null
                ? "AMBIENT DATA OFFLINE — runtime bridge not connected"
                : (newsNotice ?? standbyTitle)}
          </p>
          {/* A missing tool and a genuine no-match used to render the same
              blank pane, so a broken install read as a quiet news day. Say
              which it is. */}
          {resolverDown && storyVideoHealth?.reason !== undefined && (
            <p className="hud-standby-detail">{storyVideoHealth.reason}</p>
          )}
          {media !== null && (
            <p className="hud-standby-detail">
              {media.stream_label} · {media.source}
            </p>
          )}
        </div>
      )}
    </section>
  );
}

/* ═══════════════════════════════════════════════════════════ story reader */

/**
 * A headline, opened.
 *
 * It takes the SCREEN's half rather than covering the wall, which is the whole
 * design: the five cards stay where they are and stay clickable, so reading is
 * moving your eye left, and moving between stories is one click — not open,
 * read, close, open. The live broadcast comes back the moment he closes it.
 *
 * The owner asked for the browser first and then corrected it (2026-08-08):
 * "I don't want it to open the browser, I want an interactive UI that shows me
 * the details on every card I click." So the browser is now the LAST rung —
 * one button, for when the wire's own text is not enough — instead of the
 * first thing a click does.
 *
 * Everything on this panel is untrusted text off a public feed. It is drawn as
 * text and nothing else: no markup survives `clean_feed_text` on the Rust
 * side, and nothing here interprets what it renders.
 */
function StoryReader({
  story,
  onClose,
  onOpenExternally,
}: {
  story: AmbientNewsItem;
  onClose: () => void;
  onOpenExternally?: (url: string) => void;
}) {
  const [shotFailed, setShotFailed] = useState(false);
  const href = isOpenableArticleUrl(story.article_url) ? story.article_url : null;
  // The feed's summary is one sentence and always present; `body` is the full
  // article and arrives from NPR and Fox only. Longest wins, so a desk that
  // sends both does not get read back its own abstract.
  const summary = story.summary?.trim() ?? "";
  const body = story.body?.trim() ?? "";
  const text = body.length > summary.length ? body : summary;

  return (
    <section className="hud-reader" aria-label={`Story: ${story.title}`}>
      <header className="hud-section-label">
        <span>STORY // {story.source.toUpperCase()}</span>
        <button type="button" className="hud-reader-close" onClick={onClose}>
          [ close ]
        </button>
      </header>

      <div className="hud-reader-scroll">
        {story.image_url !== undefined && !shotFailed && (
          <figure className="hud-reader-shot">
            <img
              src={story.image_url}
              alt=""
              decoding="async"
              referrerPolicy="no-referrer"
              onError={() => setShotFailed(true)}
            />
          </figure>
        )}
        <p className="hud-reader-byline">
          {story.source}
          {story.published_at_unix_ms > 0
            ? ` · ${formatHudClock(story.published_at_unix_ms)}`
            : ""}
        </p>
        <h2 className="hud-reader-title">{story.title}</h2>
        {text !== "" ? (
          <p className="hud-reader-body">{text}</p>
        ) : (
          // Honest absence, the same rule the rest of the HUD keeps: the desk
          // filed a headline and no text, and saying so beats an empty panel
          // that reads as a loading failure.
          <p className="hud-reader-body is-absent">
            {story.source} filed this headline without a summary.
          </p>
        )}
      </div>

      {href !== null && (
        <footer className="hud-reader-actions">
          {/* The browser, demoted to where it belongs: available for the full
              piece, not the thing a click does to you. */}
          <button
            type="button"
            title={href}
            onClick={() => onOpenExternally?.(href)}
          >
            [ read the full story ↗ ]
          </button>
        </footer>
      )}
    </section>
  );
}

/* ═══════════════════════════════════════════════════════ headlines panel */

/**
 * How many headlines the panel carries.
 *
 * Fourteen, briefly, when the column was first given over to a scrolling text
 * list — and he read it back as "a whole slew of words tossed around on the
 * side. I changed my mind. Instead what I want is the top 5 headlines — then
 * put an image pertaining to that headline from a news article or something
 * next to it. 5 different rows, all evenly spaced."
 *
 * So: five, each with its picture, and no scroll. The number is the layout
 * now rather than a cap on one — five rows share the column height evenly, so
 * changing this changes how tall every card is.
 */
const HEADLINE_ROWS = 5;

/**
 * A headline's picture, or the plate it leaves behind.
 *
 * The failure is worth its own component. These URLs point at newsroom CDNs
 * that expire art, rewrite paths and rate-limit, so some fraction of them 404
 * on any given evening — and the browser's answer to a broken `<img>` is a
 * torn-page glyph and its alt text, which in a five-card news wall looks
 * exactly like the app being broken. Dropping the element restores the empty
 * plate, which is what an unillustrated story is supposed to look like.
 *
 * Keyed on `src` by the caller, so a card that scrolls a new story into the
 * same slot gets a fresh attempt rather than inheriting the last one's
 * failure.
 */
function HeadlineShot({ src }: { src: string | null }) {
  const [failed, setFailed] = useState(false);
  return (
    <figure className="hud-headline-shot">
      {src !== null && !failed && (
        <img
          src={src}
          alt=""
          /*
           * Eagerly. `loading="lazy"` was here and is wrong twice over: the
           * panel shows exactly five cards and never scrolls, so every one of
           * them is on screen from the moment it mounts and there is nothing
           * to defer — and a lazy image only loads once the browser decides it
           * has entered the viewport, which never happens in a document that
           * is not being presented. Measured: all four test images sat
           * permanently unloaded, `naturalWidth` 0, `onError` never firing, so
           * even the failure path was unreachable.
           */
          decoding="async"
          referrerPolicy="no-referrer"
          onError={() => setFailed(true)}
        />
      )}
    </figure>
  );
}

function HeadlinesPanel({
  stories,
  ambient,
  topicLabel,
  activeStory,
  onSelectStory,
  selectedStoryId,
}: {
  stories: TopStoryView[];
  ambient: AmbientHudSnapshot | null;
  topicLabel: string | null;
  activeStory: TopStoryView | null;
  onSelectStory?: (story: AmbientNewsItem) => void;
  selectedStoryId?: string | null;
}) {
  const newsStatus = buildNewsTicker(ambient, 0).status;
  const notice = statusNotice(newsStatus, "NEWS");
  const activeTitle = activeStory?.title.trim().toLowerCase() ?? null;
  /*
   * The live feed, always — never the rundown's frozen copy.
   *
   * `stories` is a snapshot taken the moment a rundown starts, and this panel
   * used to prefer it whenever it was non-empty. Nothing ever refreshed it, so
   * opening the news once pinned four headlines on screen for the rest of the
   * session while the feed behind them moved on every five minutes. That is
   * the whole of "her actual news headlines are so outdated" (owner,
   * 2026-08-07): the fetch was never late — it was current the entire time and
   * the panel was not reading it.
   *
   * A TOPIC rundown still wins, because a topic's stories are a scoped set the
   * ambient feed cannot reproduce: asking for "the news on the fires" must not
   * be answered with the general wire. What she is narrating is now carried by
   * the highlight instead of by the list, matched on the headline itself since
   * a live list has no stable rank to match on.
   */
  const rows =
    topicLabel !== null && stories.length > 0
      ? stories.slice(0, HEADLINE_ROWS).map((story) => ({
          key: `story-${story.rank}`,
          title: story.title,
          source: story.source,
          at: story.published_at_unix_ms,
          // A rundown's stories carry no artwork of their own; the card
          // falls back to its plate, which is what an unillustrated story
          // looks like either way.
          image: null as string | null,
          item: null as AmbientNewsItem | null,
          active: activeStory !== null && activeStory.rank === story.rank,
        }))
      : // Freshest-first and deduped, the same as the rundown itself. Taking
        // the feed's own first N put whichever rung answered first at the
        // top of the panel and buried anything filed since.
        freshestNewsItems(ambient?.news.items ?? [], HEADLINE_ROWS).map(
          (item, index) => ({
            key: `item-${index}`,
            title: item.title,
            source: item.source,
            at: item.published_at_unix_ms,
            image: item.image_url ?? null,
            // The whole item, because the reader needs its text and its
            // picture, not just a link. Every wire story is readable — even
            // one with no article URL has a headline, a source and a summary,
            // which is exactly what a feed with no link still gives him.
            item,
            active:
              activeTitle !== null
              && item.title.trim().toLowerCase() === activeTitle,
          }),
        );

  return (
    <section className="hud-headlines" aria-label="Top headlines">
      <header className="hud-section-label">
        {/* The reel's literal form is `TODAY_HEADLINES // WORLD // BRAVE` —
            prefix, topic, aggregator. The third segment prints only when the
            rows genuinely share one wire; BRAVE is the reel's provider, not
            ours, and this panel does not caption data it does not have. */}
        {/* `US`, not `WORLD` — the desks behind this panel are national now
            (owner: "the most up-to-date headlines happening around the united
            states"), and a label that says WORLD over a US wire is just a
            wrong caption. */}
        <span>
          TODAY_HEADLINES // {topicLabel !== null ? topicLabel : "US"}
          {rows.length > 0 &&
          new Set(rows.map((row) => row.source)).size === 1
            ? ` // ${rows[0].source.toUpperCase()}`
            : ""}
        </span>
        <span className="hud-section-meta">
          {rows.length > 0 ? `${rows.length} WIRED` : "NO WIRE"}
        </span>
      </header>
      {rows.length === 0 ? (
        <p className="hud-empty">{notice ?? "no headlines reported"}</p>
      ) : (
        <ol className="hud-headline-rows">
          {rows.map((row, index) => {
            const opens = row.item !== null;
            const card = (
              <>
                {/* The picture, then the words. The plate exists whether or
                    not there is anything to put on it, so a story nobody
                    illustrated keeps its slot and the five rows stay even —
                    which is the half of the request a missing image would
                    otherwise quietly break. */}
                <HeadlineShot key={row.image ?? "none"} src={row.image} />
                <div className="hud-headline-body">
                  <span className="hud-headline-rank">
                    {String(index + 1).padStart(2, "0")}
                  </span>
                  <p className="hud-headline-title">{row.title}</p>
                  <p className="hud-headline-source">
                    {row.source}
                    {row.at > 0 ? ` · ${formatHudClock(row.at)}` : ""}
                  </p>
                </div>
              </>
            );
            return (
              <li
                key={row.key}
                className={`hud-headline-row${row.active ? " is-active" : ""}${
                  opens ? " is-linked" : ""
                }${row.item !== null && row.item.story_id === selectedStoryId ? " is-open" : ""}`}
              >
                {/*
                  * A button, not an anchor.
                  *
                  * An `<a href>` inside a Tauri webview navigates the webview
                  * — it would replace Eevee with cbsnews.com and there is no
                  * back. The article goes to his real browser through the
                  * opener plugin instead, so the app stays the app.
                  *
                  * `title` carries the destination so the status-bar habit
                  * still works: a headline is untrusted text from a wire, and
                  * he should be able to see where a click goes before making
                  * it. A story with no link renders no button at all.
                  */}
                {opens ? (
                  <button
                    type="button"
                    className="hud-headline-card hud-headline-open"
                    aria-expanded={row.item!.story_id === selectedStoryId}
                    onClick={() => onSelectStory?.(row.item as AmbientNewsItem)}
                  >
                    {card}
                  </button>
                ) : (
                  <div className="hud-headline-card">{card}</div>
                )}
              </li>
            );
          })}
        </ol>
      )}
    </section>
  );
}

/* ═══════════════════════ chart panel and console panel: removed 2026-08-07
 *
 * `ChartPanel` (the INDICES card and its sparkline) and `ConsolePanel` (a
 * second copy of the conversation) lived here and owned the whole right-hand
 * column between them. The owner: "get rid of this chat thing and that stocks
 * card ... I want Today's Headlines taking up that entire empty space on the
 * right, and the leftover space on the bottom to be filled with a bigger
 * viewing screen."
 *
 * Neither is lost. The conversation has a real destination in the Chat tab —
 * `ChatSurface`, full height, speakers named, nothing on it ever rewritten —
 * and the market data is still on screen in `MarketTape`, the ticker across
 * the top, which is where a news channel puts it. What went is the duplication
 * and the two thirds of a screen it was costing.
 *
 * The card was deleted once before, on 2026-08-05, and came back on 2026-08-06
 * under the 1:1-with-the-reel direction. It is going again on his explicit
 * instruction about this screen specifically; if the reel's chart card is ever
 * wanted back, it belongs on a surface that is about markets, not on the one
 * he asked to be about news. Git history holds both implementations.
 */

/* ═══════════════════════════════════════════════════════════════════ orb */

function HudOrb({
  reading,
  muted,
  onToggleMute,
}: {
  reading: PresenceReading;
  muted?: boolean;
  onToggleMute?: () => void;
}) {
  return (
    <div
      className="hud-orb"
      role="status"
      aria-live="polite"
      aria-label={`Eevee status: ${reading.label}. ${reading.detail}`}
      data-semantic={reading.semantic}
      data-health={reading.health}
      data-muted={muted ? "true" : undefined}
    >
      {/* THE ONE EEVEE RING — identical on every surface, and on this one it
          is also the microphone switch.

          This surface used to scatter sixteen `.hud-orb-speck`s around the
          ring from its own seeded sequence. The ring throws its own debris
          now (`EeveeRing`, MOTES), on every surface rather than on this one,
          so keeping these would put two independent particle fields around
          the same orb here and one everywhere else — which is the fork of
          THE ONE RING the component's own note warns about. */}
      <EeveeRing muted={muted} onToggleMute={onToggleMute} />
      {reading.attention > 0 && (
        <span
          className="hud-orb-attention"
          aria-label={`${reading.attention} waiting on you`}
        >
          {reading.attention}
        </span>
      )}
    </div>
  );
}

/* ═══════════════════════════════════════════════════════════════════ HUD */

export default function JarvisHud(props: JarvisHudProps) {
  const presence = resolvePresence({
    snapshot: props.snapshot,
    state: props.state,
    connected: props.connected,
    recording: props.recording,
  });
  const marketPanel = buildMarketPanel(props.ambient);
  const stories = props.stories ?? buildTopStories(props.ambient);
  const caption = STATE_CAPTION[presence.semantic] ?? presence.label;

  return (
    <section
      className={`jarvis-hud is-${presence.semantic} health-${presence.health}${
        props.entering === true ? " is-entering" : ""
      }${props.leaving === true ? " is-leaving" : ""}`}
      aria-label="Eevee ambient HUD"
    >
      <MarketTape panel={marketPanel} />
      <div className="hud-gridlines" aria-hidden="true" />

      {/*
        * Two panels, one job each (owner, 2026-08-07: "get rid of this chat
        * thing and that stocks card ... I want Today's Headlines taking up
        * that entire empty space on the right, and the leftover space on the
        * bottom to be filled with a bigger viewing screen").
        *
        * The chart card and the transcript are gone from this view. Neither
        * was news: the conversation has its own destination in the Chat tab —
        * where it is now a full-height, properly labelled transcript — and
        * putting a second copy of it here cost the headlines two thirds of
        * their column and the screen a third of its height. What is left is
        * what a news wall is: something to watch, and what is happening.
        */}
      <div className="hud-stage">
        {/* The screen never leaves. Opening a story changes what plays on it
            — footage for that story instead of the standing live channel —
            which is the other half of the click: "as soon as I click it, a
            relevant video starts playing on the media player." */}
        <BroadcastPane
          ambient={props.ambient}
          channelStream={props.channelStream ?? null}
          channelPending={props.channelPending ?? null}
          storyVideo={props.storyVideo ?? null}
          storyHeadline={props.storyHeadline ?? null}
          storyVideoHealth={props.storyVideoHealth ?? null}
          preferStoryFootage={props.openStory != null}
        />

        <div className="hud-column-right">
          {/* The card he opened takes this column — the same side it was
              already on, expanded, with its picture grown rather than
              swapped for a different view. The list comes back on close. */}
          {props.openStory != null ? (
            <StoryReader
              story={props.openStory}
              onClose={() => props.onCloseStory?.()}
              onOpenExternally={props.onOpenStoryExternally}
            />
          ) : (
            <HeadlinesPanel
              stories={stories}
              ambient={props.ambient}
              topicLabel={props.topicLabel ?? null}
              activeStory={props.activeStory ?? null}
              onSelectStory={props.onSelectStory}
              selectedStoryId={null}
            />
          )}
          {/* The reel's blue activity bar — lit only while a turn is actually
              in flight, so it is a reading rather than decoration. It sat
              under the chart; with the chart gone it sits at the foot of the
              column, which is the same thing it always was: a hairline that
              says she is working. */}
          {(presence.semantic === "thinking" ||
            presence.semantic === "speaking" ||
            presence.semantic === "executing") && (
            <div
              className="hud-progress"
              role="status"
              aria-label={`Eevee is ${presence.semantic}`}
            >
              <span className="hud-progress-fill" aria-hidden="true" />
            </div>
          )}
        </div>
      </div>

      {props.breaking != null && (
        <div className="hud-breaking" role="status">
          <span className="hud-breaking-tag">BREAKING</span>
          <span className="hud-breaking-title">{props.breaking.title}</span>
          <span className="hud-breaking-source">{props.breaking.source}</span>
        </div>
      )}

      {props.awayBrief != null && props.awayBrief.briefable && (
        <div className="hud-away-overlay">
          <AwayBrief brief={props.awayBrief} formatClock={formatHudClock} />
        </div>
      )}

      {/* Bottom-corner tags, the reel's tiny bracketed flags — real state.
          Bottom-LEFT: the right corner is the shell's reel-command-bar
          (dash_A puts the [reasoning]/[new chat]/[sleep] row there). */}
      <div className="hud-tags tags-left" role="status">
        {props.onExit !== undefined && (
          <button
            type="button"
            className="hud-tag-button"
            onClick={props.onExit}
          >
            [ &gt; exit ]
          </button>
        )}
        <span>[ {caption} ]</span>
        <span>[ mic:{props.recording ? "live" : "off"} ]</span>
        <span>[ link:{props.connected ? "ok" : "down"} ]</span>
      </div>

      {props.showOrb !== false && (
        <HudOrb reading={presence} muted={props.muted} onToggleMute={props.onToggleMute} />
      )}
      <HudDock items={props.dock ?? []} onSelect={props.onSelectWidget} />
    </section>
  );
}
