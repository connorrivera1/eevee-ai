import type {
  AmbientHudSnapshot,
  AmbientMarketInstrument,
  AmbientNewsItem,
  AmbientSectionStatus,
} from "./ambientHud";
import type { MissionControlSnapshot } from "./types";
import { activeScheduledJobs } from "./schedulingModel";

export interface MarketRowView {
  id: string;
  label: string;
  price: string;
  change: string;
  direction: "up" | "down" | "flat";
  source: string;
}

/**
 * The tape, ready to render.
 *
 * There is deliberately no `attribution` field. The tape used to end each run
 * with "YAHOO FINANCE · COINBASE" and the chart carried the same provider name
 * under the price. The owner, 2026-08-04: "Get rid of the stock yahoo icon at
 * the top, i don't want it there anymore." The quotes are the data; the vendor
 * that fetched them is not something he asked to look at all day.
 *
 * There is no `chart` field either, and no `ChartView`. The right-hand column
 * opened with a MARKETS card — an S&P sparkline over its price — above the
 * transcript. The owner, 2026-08-05: "I said get rid of this card at the top
 * and let me scroll." The tape along the top edge already carries every quote;
 * the column below it is the conversation and nothing else.
 */
export interface MarketPanelView {
  status: AmbientSectionStatus | { state: "absent" };
  rows: MarketRowView[];
}

export interface TickerView {
  current: AmbientNewsItem | null;
  status: AmbientSectionStatus | { state: "absent" };
}

export interface ComingUpItem {
  at_unix_ms: number | null;
  label: string;
  kind: "schedule" | "headline";
  flag?: string;
}

export interface BriefingLine {
  id: string;
  at_unix_ms: number;
  text: string;
  kind: "narration" | "headline" | "system";
  tone: "info" | "working" | "attention";
}

/** Below this |change_percent| a move renders as flat rather than a sign. */
const FLAT_CHANGE_PERCENT = 0.005;

const MINUS_SIGN = "−";

function formatPrice(value: number): string {
  const [whole, decimals] = Math.abs(value).toFixed(2).split(".");
  const grouped = whole.replace(/\B(?=(\d{3})+(?!\d))/g, ",");
  return `${value < 0 ? MINUS_SIGN : ""}${grouped}.${decimals}`;
}

function directionForChange(changePercent: number): "up" | "down" | "flat" {
  if (Math.abs(changePercent) < FLAT_CHANGE_PERCENT) return "flat";
  return changePercent > 0 ? "up" : "down";
}

function formatChangePercent(changePercent: number): string {
  const magnitude = Math.abs(changePercent).toFixed(2);
  // A move that rounds to zero keeps the neutral plus rather than "−0.00%".
  const sign = magnitude === "0.00" || changePercent > 0 ? "+" : MINUS_SIGN;
  return `${sign}${magnitude}%`;
}

function marketRow(instrument: AmbientMarketInstrument): MarketRowView {
  return {
    id: instrument.instrument_id,
    label: instrument.label,
    price: formatPrice(instrument.price),
    change: formatChangePercent(instrument.change_percent),
    direction: directionForChange(instrument.change_percent),
    source: instrument.source,
  };
}

export function buildMarketPanel(
  ambient: AmbientHudSnapshot | null,
): MarketPanelView {
  if (!ambient) {
    return { status: { state: "absent" }, rows: [] };
  }
  return {
    status: ambient.market.status,
    rows: ambient.market.instruments.map(marketRow),
  };
}

export function buildNewsTicker(
  ambient: AmbientHudSnapshot | null,
  nowMs: number,
  dwellMs = 8000,
): TickerView {
  if (!ambient) {
    return { current: null, status: { state: "absent" } };
  }
  const items = ambient.news.items;
  if (items.length === 0) {
    return { current: null, status: ambient.news.status };
  }
  const index = Math.floor(nowMs / dwellMs) % items.length;
  return { current: items[index], status: ambient.news.status };
}

export function buildComingUp(
  snapshot: MissionControlSnapshot | null,
  ambient: AmbientHudSnapshot | null,
  nowMs: number,
): ComingUpItem[] {
  const scheduled: ComingUpItem[] = [];
  const scheduling = snapshot?.scheduling;
  if (scheduling) {
    const titles = new Map(
      scheduling.schedules.map((schedule) => [schedule.schedule_id, schedule.title]),
    );
    const jobTimesBySchedule = new Map<string, Set<number>>();
    for (const job of activeScheduledJobs(scheduling.jobs)) {
      if (job.scheduled_for_unix_ms <= nowMs) continue;
      const times = jobTimesBySchedule.get(job.schedule_id) ?? new Set<number>();
      times.add(job.scheduled_for_unix_ms);
      jobTimesBySchedule.set(job.schedule_id, times);
      scheduled.push({
        at_unix_ms: job.scheduled_for_unix_ms,
        label: titles.get(job.schedule_id) ?? job.tool_id,
        kind: "schedule",
        ...(job.approval_required || job.status === "awaiting_approval"
          ? { flag: "NEEDS APPROVAL" }
          : {}),
      });
    }
    for (const schedule of scheduling.schedules) {
      if (!schedule.enabled || schedule.cancelled) continue;
      const nextRun = schedule.next_run_unix_ms;
      if (nextRun === null || nextRun <= nowMs) continue;
      // A materialized job already covers this occurrence; listing the
      // schedule too would show the same run twice.
      if (jobTimesBySchedule.get(schedule.schedule_id)?.has(nextRun)) continue;
      scheduled.push({
        at_unix_ms: nextRun,
        label: schedule.title,
        kind: "schedule",
        ...(schedule.requires_approval ? { flag: "NEEDS APPROVAL" } : {}),
      });
    }
    scheduled.sort(
      (left, right) =>
        (left.at_unix_ms ?? 0) - (right.at_unix_ms ?? 0)
        || left.label.localeCompare(right.label),
    );
  }
  const headlines = freshestNewsItems(ambient?.news.items ?? [], 3)
    .map(
      (item): ComingUpItem => ({
        at_unix_ms: item.published_at_unix_ms,
        label: item.title,
        kind: "headline",
      }),
    );
  return [...scheduled, ...headlines].slice(0, 6);
}

export function buildBriefingFeed(
  snapshot: MissionControlSnapshot | null,
  ambient: AmbientHudSnapshot | null,
  cap = 24,
): BriefingLine[] {
  const lines: BriefingLine[] = [];
  for (const entry of snapshot?.narration ?? []) {
    lines.push({
      id: `narration:${entry.narration_id}`,
      at_unix_ms: entry.at_unix_ms,
      text: entry.line,
      kind: "narration",
      tone: entry.active
        ? "working"
        : entry.kind === "awaiting_approval"
            || entry.kind === "blocked"
            || entry.kind === "failed"
          ? "attention"
          : "info",
    });
  }
  for (const item of ambient?.news.items ?? []) {
    const title = item.title.trim().toUpperCase();
    const summary = item.summary.trim();
    lines.push({
      id: `headline:${item.published_at_unix_ms}:${item.title}`,
      at_unix_ms: item.published_at_unix_ms,
      text: summary ? `${title} — ${summary}` : title,
      kind: "headline",
      tone: "info",
    });
  }
  for (const subsystem of snapshot?.system_status.subsystems ?? []) {
    const availability = subsystem.availability;
    if (availability.state === "healthy" || availability.state === "not_integrated") {
      continue;
    }
    lines.push({
      id: `system:${subsystem.id}`,
      // Subsystem availability carries no event time on the wire; zero keeps
      // these from outranking genuinely timestamped lines instead of
      // inventing a recency they do not have.
      at_unix_ms: 0,
      text: `${subsystem.name}: ${availability.reason}`,
      kind: "system",
      tone: "attention",
    });
  }
  return lines
    .sort(
      (left, right) =>
        right.at_unix_ms - left.at_unix_ms || left.id.localeCompare(right.id),
    )
    .slice(0, cap);
}

export function greetingForHour(
  hour: number,
): "GOOD MORNING" | "GOOD AFTERNOON" | "GOOD EVENING" {
  if (hour >= 5 && hour <= 11) return "GOOD MORNING";
  if (hour >= 12 && hour <= 16) return "GOOD AFTERNOON";
  return "GOOD EVENING";
}

export function formatHudClock(nowMs: number): string {
  const date = new Date(nowMs);
  const hours = String(date.getHours()).padStart(2, "0");
  const minutes = String(date.getMinutes()).padStart(2, "0");
  return `${hours}:${minutes}`;
}

/* `normalizeSeries` scaled a market series into the HUD's sparkline and went
   with the chart card it drew. Composed surfaces chart with their own
   `chartGeometry` (ComposedSurfaceView), so nothing was left calling it. */

export interface TopStoryView {
  rank: number;
  title: string;
  summary: string;
  source: string;
  published_at_unix_ms: number;
  image_url?: string;
  /**
   * The article itself, carried through so a picture panel can point back at
   * the story it illustrates. Optional because a feed need not send a link.
   */
  article_url?: string;
}

/**
 * A headline reduced to the part that identifies the story.
 *
 * Aggregators hand the same story back under punctuation and casing that
 * drift between fetches, and Google News in particular appends " - Reuters"
 * to a title that another rung already carried bare. Comparing raw titles
 * therefore let one event occupy two of the three slots.
 */
function headlineKey(title: string): string {
  return title
    .toLowerCase()
    .replace(/\s+[-–—|]\s+[^-–—|]{2,40}$/u, "")
    .replace(/[^\p{L}\p{N}]+/gu, " ")
    .trim();
}

/**
 * Newest first, one row per story.
 *
 * The owner, 2026-08-04: "The news feeds are not up to date, I always need
 * the most up to date top three headlines." The provider refreshes on its own
 * cadence, but every consumer here took `items.slice(0, n)` — feed order,
 * which is the order the *rungs* were concatenated in, not publication order.
 * So a rung that answered first pinned its stories to the top of the panel and
 * a genuinely newer headline filed underneath it was never shown. Sorting is
 * done here, once, so the tape, the rundown and the panel cannot disagree
 * about which three stories are the current three.
 *
 * Items with no publication time sort last rather than first: an absent
 * timestamp is unknown recency, and treating zero as "the epoch" is at least
 * honest about ranking it below anything that reported one.
 */
export function freshestNewsItems(
  items: readonly AmbientNewsItem[],
  cap = 3,
): AmbientNewsItem[] {
  const seen = new Set<string>();
  const unique: AmbientNewsItem[] = [];
  for (const item of [...items].sort(
    (left, right) =>
      right.published_at_unix_ms - left.published_at_unix_ms
      // Ties broken by title so the order is stable across renders rather
      // than dependent on the sort's own tie handling.
      || left.title.localeCompare(right.title),
  )) {
    const key = headlineKey(item.title);
    if (key === "" || seen.has(key)) continue;
    seen.add(key);
    unique.push(item);
    if (unique.length >= cap) break;
  }
  return unique;
}

/**
 * The three lead stories for the on-request news surface. Titles and
 * summaries are the newsroom's own RSS text verbatim — Eevee displays
 * them, it does not rewrite them (untrusted external content stays quoted,
 * never invented).
 */
export function buildTopStories(
  ambient: AmbientHudSnapshot | null,
): TopStoryView[] {
  if (ambient === null) return [];
  return topStoriesFromItems(ambient.news.items, 3);
}

/**
 * What Eevee says out loud when the news surface comes up: the exact
 * headlines on screen, in order, attributed to the newsroom that filed them.
 * It reads what is displayed — it never summarizes stories it does not have.
 */
export function buildNewsNarrationSegments(
  stories: TopStoryView[],
  sceneId = "news",
  details?: (string | null)[],
  framing?: { open: string | null; close: string | null },
): { id: string; sceneId: string; text: string }[] {
  if (stories.length === 0) {
    // The one place a fixed sentence still leaves this function, and it is a
    // deliberate trade: this path exists precisely because the feed — and
    // often the network behind the model — is down, so "route it through
    // generation" is not available by construction. The sentence is kept
    // short, factual, and rare enough (an EMPTY feed) that it cannot rot into
    // a catchphrase. Everything else this function once scripted is gone.
    return [
      {
        id: `${sceneId}-empty`,
        sceneId,
        text: "The news feed is down, so there's nothing to read from.",
      },
    ];
  }
  // No scripted scaffolding. This function used to wrap every story in a
  // fixed opener ("Starting with", "Next,", "And third,") and follow it with
  // a fixed handoff ("Moving on.", "Next story."), plus a stock lead line —
  // all spoken as their own audio segments regardless of what the engine
  // composed. That is the filler the owner reported hearing, and no amount of
  // prompt rewriting could have removed it, because the model never produced
  // it. It is also exactly what `prompt.rs` already bans in conversation
  // ("stock phrases", "scripted conversational reactions"); the rundown had
  // simply been holding itself to a laxer standard than the rest of Eevee
  /*
   * The opener and the closer, when Eevee composed them.
   *
   * These are NOT scripted scaffolding coming back — the thing this function
   * had removed and must never grow again is a FIXED sentence the app supplies
   * ("Starting with", "Moving on"). These two are hers, generated for today's
   * material, and they exist because the rundown he asked to sound like has
   * both: "Pulling up world news. Happy May 7th, sir..." at the front and
   * "shaping up to be another absolute thrilling day on earth" at the back.
   * Absent when generation is unavailable, in which case the rundown simply
   * starts and ends on its stories, as it did before.
   *
   * Their ids carry no `-story-N`, so the segment callback that moves the wall
   * leaves the screen where it is while they play — the opener talks over
   * whatever was already up, and the closer holds the last story.
   */
  const open = (framing?.open ?? "").trim();
  const close = (framing?.close ?? "").trim();
  const framed = (id: string, text: string) => ({
    id: `${sceneId}-${id}`,
    sceneId,
    text: text.endsWith(".") || text.endsWith("!") || text.endsWith("?")
      ? text
      : `${text}.`,
  });

  const spoken = stories.flatMap((story) => {
    const composed = (details?.[story.rank - 1] ?? "").trim();
    if (composed !== "") {
      // Eevee's own words, spoken as one segment with nothing wrapped
      // around them. The transition, if the story needs one, is the model's
      // job and belongs inside the sentence.
      return [{
        id: `${sceneId}-story-${story.rank}`,
        sceneId,
        text: composed.endsWith(".") ? composed : `${composed}.`,
      }];
    }
    // Nothing composed — the engine failed or was unavailable. Read what is
    // on screen, attributed to whoever filed it, and stop. A plain headline
    // is honest; colour invented to make it sound less plain would not be.
    const lines = [{
      id: `${sceneId}-story-${story.rank}`,
      sceneId,
      text: `${story.source}: ${story.title}.`,
    }];
    const summary = story.summary.trim();
    if (summary !== "") {
      lines.push({
        id: `${sceneId}-story-${story.rank}-detail`,
        sceneId,
        text: summary.endsWith(".") ? summary : `${summary}.`,
      });
    }
    return lines;
  });

  return [
    ...(open !== "" ? [framed("open", open)] : []),
    ...spoken,
    ...(close !== "" ? [framed("close", close)] : []),
  ];
}

export interface BreakingNews {
  title: string;
  summary: string;
  source: string;
  published_at_unix_ms: number;
}

/** Stories newer than this are candidates for a breaking-news interrupt. */
export const BREAKING_WINDOW_MS = 45 * 60 * 1000;

/**
 * A genuinely new story Eevee has not already shown the owner. Returns null
 * unless the feed carries an item that is both recent and unseen, so a
 * routine refresh never fires an alert.
 */
export function detectBreakingNews(
  ambient: AmbientHudSnapshot | null,
  seenTitles: ReadonlySet<string>,
  nowMs: number,
  windowMs: number = BREAKING_WINDOW_MS,
): BreakingNews | null {
  if (ambient === null || ambient.news.status.state === "offline") return null;
  const fresh = ambient.news.items
    .filter((item) => nowMs - item.published_at_unix_ms <= windowMs)
    .filter((item) => !seenTitles.has(item.title))
    .sort((a, b) => b.published_at_unix_ms - a.published_at_unix_ms);
  const lead = fresh[0];
  if (lead === undefined) return null;
  return {
    title: lead.title,
    summary: lead.summary,
    source: lead.source,
    published_at_unix_ms: lead.published_at_unix_ms,
  };
}

/** What Eevee says when she catches a story mid-session. */
export function breakingNewsLine(breaking: BreakingNews): string {
  return `Breaking, from ${breaking.source}: ${breaking.title}.`;
}

/**
 * "Put on Fox News" names a channel; "pull up the news" does not. Returns the
 * requested source when the owner named one, so the media pane can honor it.
 */
/** Channels the Rust resolver knows how to reach. */
const CHANNEL_PATTERNS: { source: string; pattern: RegExp }[] = [
  { source: "Fox Weather", pattern: /\bfox weather\b/i },
  { source: "Fox News", pattern: /\bfox(?: news)?\b/i },
  { source: "CBS News", pattern: /\bcbs(?: news)?\b/i },
  { source: "ABC News", pattern: /\babc(?: news)?\b/i },
  { source: "NBC News", pattern: /\bnbc(?: news)?\b/i },
  { source: "Sky News", pattern: /\bsky(?: news)?\b/i },
  { source: "Al Jazeera", pattern: /\bal ?jazeera\b/i },
  { source: "DW News", pattern: /\bdw(?: news)?\b/i },
];

/**
 * The first network named anywhere in the utterance.
 *
 * Unanchored, so only safe where something else in the sentence has already
 * established that a channel is what is being asked for — every one of these
 * names is also an ordinary subject a story can be about.
 */
function namedChannel(text: string): string | null {
  return (
    CHANNEL_PATTERNS.find(({ pattern }) => pattern.test(text))?.source ?? null
  );
}

export function detectNewsChannel(text: string): string | null {
  const trimmed = text.trim();
  if (
    !/^(?:put on|switch to|turn on|play|pull up|show(?: me)?|open|watch|stream)\b/i.test(
      trimmed,
    )
  ) {
    return null;
  }
  return namedChannel(trimmed);
}

/**
 * "Pull up the live stream of current news" without naming a network: any
 * live/stream phrasing aimed at the news tunes the pane to the first
 * reachable channel on the resolver's ladder.
 */
export function isLiveNewsIntent(text: string): boolean {
  const trimmed = text.trim();
  if (trimmed === "") return false;
  if (!/\b(?:news|broadcast|coverage)\b/i.test(trimmed)) return false;
  return (
    /\blive\s*-?\s*stream/i.test(trimmed) ||
    /\bstream\b/i.test(trimmed) ||
    /\blive\b/i.test(trimmed) ||
    /^put on the news\b/i.test(trimmed)
  );
}

/**
 * Surfaces that mean "the big broadcast wall", as the owner might name it.
 *
 * A noun phrase rather than a single word, because the bare words are all
 * ambiguous: "broadcast" is also what a rundown is, "news" is the subject of
 * half of everything he says, and "wall" on its own is a place a story
 * happened at.
 */
const MEDIA_SURFACE_NOUN =
  /\b(?:media|broadcast|video|news|tv|television|cinema|theat(?:re|er))\s+(?:screen|wall|view|pane|mode|surface|room|deck|display)\b|\bbig\s+screen\b|\bthe\s+wall\b/i;

/**
 * An explicit instruction to *move there*, as opposed to a mention of it.
 *
 * Broader than `EXPLICIT_RAISE` because this one is qualified by the surface
 * noun above and can afford to be: "throw it up on the media wall" and "flip
 * over to the broadcast view" are the same request in two dialects.
 */
const MEDIA_SURFACE_MOVE =
  /\b(?:take|bring)\s+me\b|\b(?:go|switch|cut|jump|head|flip|move)\s+(?:back\s+)?(?:to|over)\b|\b(?:put|throw|show|open|pull|bring|give|launch|raise|display)\b/i;

/**
 * "Alright take me to the media screen and put on a live broadcast."
 *
 * The full-screen broadcast wall is opt-in now (owner direction): a news
 * briefing opens the *map* and works the panel wall around it, and the big
 * media surface appears only when he asks for it by name. He will phrase
 * that differently every time, so the test is structural rather than one
 * remembered sentence — an explicit move aimed at a surface noun.
 *
 * Both halves are required, and each is load-bearing. Without the noun,
 * "switch over to Bordeaux" would take the screen; without the move,
 * "what's on the big screen" — a question — would.
 */
export function isMediaScreenIntent(text: string): boolean {
  const trimmed = text.trim();
  if (trimmed === "") return false;
  return MEDIA_SURFACE_NOUN.test(trimmed) && MEDIA_SURFACE_MOVE.test(trimmed);
}

/** The broadcast wall, and what should be playing on it when it arrives. */
export interface MediaScreenRequest {
  /**
   * What to tune to, ready for the channel resolver. Null when he asked for
   * the surface and nothing in particular on it.
   */
  channel: string | null;
}

/**
 * Does this utterance ask for the broadcast wall — and if so, with what on it?
 *
 * Null means it does not, and null is the common answer: every other
 * news-shaped request now lands on the map, which is the briefing surface.
 * That inversion is the whole of the owner's direction here, so it is stated
 * once, in one function, rather than as three branches repeated down both the
 * spoken and the typed ladder where they could drift apart.
 *
 * Three ways in, in decreasing specificity: he named the surface (and perhaps
 * a channel with it), he named a channel, or he asked for something live.
 * The last two are already unambiguous requests for a broadcast — "put on Sky
 * News" has no other reading — so they need no surface noun.
 */
export function routeMediaScreenRequest(
  text: string,
): MediaScreenRequest | null {
  const trimmed = text.trim();
  if (trimmed === "") return null;
  if (isMediaScreenIntent(trimmed)) {
    // The surface noun has already established that a broadcast is what he
    // wants, so a network named anywhere in the sentence counts — "throw Al
    // Jazeera up on the media wall" puts the opener nowhere near the name.
    const named = namedChannel(trimmed);
    if (named !== null) return { channel: named };
    // "…and put on a live broadcast of the news": nothing named, so the
    // resolver's ladder picks, rather than leaving him on a dark wall.
    return { channel: isLiveNewsIntent(trimmed) ? "live news" : null };
  }
  // A *named* network with no surface noun is still unambiguous — "put on Al
  // Jazeera" can only mean the wall.
  const channel = detectNewsChannel(trimmed);
  if (channel !== null) return { channel };
  // `isLiveNewsIntent` alone is NOT, and it used to fall through to here.
  //
  // Its noun set contains "coverage", which is also in `COVERAGE_NOUNS`. The
  // two detectors disagree over the same word and this one ran first, so
  // "show me live coverage of the protests in Seattle" tuned a generic live
  // stream onto the full-screen wall: the map never opened, no widgets were
  // gathered, and Seattle was never mentioned again. That is precisely the
  // hijack the owner ruled out — "only when I say 'take me to the media
  // screen' should it take me to this big media screen".
  //
  // So a bare live-news intent no longer claims the wall. It falls through to
  // the coverage path, which can put the same footage on the map beside the
  // place it is about. The wall still opens on an explicit surface noun
  // (handled above) or a named network.
  return null;
}

/**
 * "News about X" / "what's the latest on X" / "sports news" — the owner
 * named a subject, so the rundown is built for that subject instead of the
 * general feed. Returns the topic text, or null for the general ask.
 */
/** Subjects that mean "the general news", not a specific topic. */
const GENERIC_TOPICS =
  /^(?:the|world|live|latest|current|today'?s?|everything|things|it|stuff|the world)$/i;

/**
 * Words that point back at something already said or already on screen.
 *
 * These are never a subject to go and search for. "What's going on with that?"
 * used to extract the topic `"that"` and run a news query for the literal word
 * — and worse, claiming the utterance meant it never reached the
 * conversational path, so a follow-up about the story Eevee had *just read
 * out* restarted the rundown instead of answering it. That is the "the
 * conversation has to start over" complaint, in one regex.
 */
const ANAPHORA =
  /^(?:that|this|it|those|these|them|they|he|she|him|her|there|the same|the story|that one|the one)$/i;

/** An anaphor anywhere in the sentence, not just as the whole subject. */
const ANAPHORIC_REFERENCE =
  /\b(?:that|those|this|these|them|they|it|its|there)\b|\b(?:the\s+)?(?:first|second|third|fourth|last)\s+(?:one|story|item|headline)\b/i;

/** An explicit instruction to put something on screen. */
const EXPLICIT_RAISE =
  /\b(?:show|pull\s+up|bring\s+up|put\s+on|open|display|give\s+me|switch\s+to|go\s+to)\b/i;

/**
 * "Where did this happen?" — asking to be shown the place behind whatever is
 * in play, rather than naming a place to fly to.
 *
 * Separate from `detectMapIntent` on purpose: that one extracts a *named*
 * place ("map of London") and correctly refuses a bare pronoun, because
 * geocoding the word "that" is meaningless. This one is the opposite case —
 * the place is not in the sentence at all, it has to be worked out from the
 * story in play — so it returns a yes/no and the caller supplies the subject.
 */
const STORY_LOCATION_PATTERNS: RegExp[] = [
  /\bwhere\s+(?:did|does|is|was|are|were)\s+(?:that|this|it|they|these|those|the\s+\w+)\b/i,
  /\bwhere(?:'?s| is)\s+(?:that|this|it)\b/i,
  /\bwhere\s+in\s+the\s+world\b/i,
  /\bwhereabouts?\b/i,
  /\bwhere\s+exactly\b/i,
  /\bshow\s+me\s+where\b/i,
  /\bput\s+(?:that|this|it)\s+on\s+(?:a|the)\s+map\b/i,
  /\bmap\s+(?:that|this|it)\b/i,
  /\bwhere\s+(?:is|are)\s+(?:all\s+)?(?:this|that|it)\s+(?:happening|coming from)\b/i,
];

export function isStoryLocationIntent(text: string): boolean {
  const trimmed = text.trim();
  if (trimmed === "") return false;
  return STORY_LOCATION_PATTERNS.some((pattern) => pattern.test(trimmed));
}

/**
 * "Show me more on this" — asking to widen out on the subject in play rather
 * than to be told one more sentence about it.
 */
const MORE_ON_TOPIC_PATTERNS: RegExp[] = [
  /\b(?:show|pull\s+up|bring\s+up|give)\s+me\s+more\b/i,
  /\bmore\s+(?:on|about)\s+(?:that|this|it|the\s+story)\b/i,
  /\bwhat\s+else\s+(?:is\s+there|do\s+you\s+have|have\s+you\s+got)\b/i,
  /\b(?:other|more)\s+(?:clips?|videos?|footage|angles?|coverage|articles?|sources?)\b/i,
  /\beverything\s+(?:on|about)\s+(?:that|this|it)\b/i,
  /\bdig\s+(?:in|into)\b/i,
];

export function isMoreOnTopicIntent(text: string): boolean {
  const trimmed = text.trim();
  if (trimmed === "") return false;
  return MORE_ON_TOPIC_PATTERNS.some((pattern) => pattern.test(trimmed));
}

/**
 * Is this a follow-up about what is already on screen, rather than a request
 * for something new?
 *
 * Deliberately conservative, and asymmetric on purpose: a false negative just
 * leaves today's behaviour (the surface comes up again), while a false
 * positive would stop the news surface appearing when it was genuinely asked
 * for. So an explicit "show me…" always wins, and only a bare anaphoric
 * question counts as a follow-up.
 */
export function isFollowUpUtterance(text: string): boolean {
  const trimmed = text.trim();
  if (trimmed === "") return false;
  if (EXPLICIT_RAISE.test(trimmed)) return false;
  return ANAPHORIC_REFERENCE.test(trimmed);
}

export function detectNewsTopic(text: string): string | null {
  const trimmed = text.trim();
  if (trimmed === "" || NEWS_EXCLUSIONS.some((p) => p.test(trimmed))) {
    return null;
  }
  // A named channel is a tuning request, not a topic.
  if (detectNewsChannel(trimmed) !== null) return null;
  const candidates: (string | undefined)[] = [
    // "news about X", "the latest on X", "headlines regarding X"
    //
    // `in|from|out of` are here because he says them and they were missing:
    // "what's the news in the united states" extracted NOTHING, fell through to
    // `isNewsIntent`, and gave him the generic world rundown — the same one
    // every time, whatever he had asked about. `for` and `with` were already
    // covered, which is what made the gap hard to see.
    /\b(?:news|headlines|stories|the latest|latest)\s+(?:about|on|regarding|for|with|in|from|out of)\s+(.{2,60}?)[?.!]*$/i.exec(
      trimmed,
    )?.[1],
    // "what's going on with X", "what's happening in X", "what's new with X"
    /\b(?:what'?s|whats|what is|anything)\s+(?:going on|happening|new|the latest)\s+(?:with|in|on|at|around)\s+(.{2,60}?)[?.!]*$/i.exec(
      trimmed,
    )?.[1],
    // "any updates on X", "updates about X", "developments on X"
    /\b(?:any\s+)?(?:updates?|developments?|movement)\s+(?:on|about|with|in)\s+(.{2,60}?)[?.!]*$/i.exec(
      trimmed,
    )?.[1],
    // "catch me up on X", "fill me in on X", "brief me on X"
    /\b(?:catch me up|fill me in|brief me)\s+(?:on|about)\s+(.{2,60}?)[?.!]*$/i.exec(
      trimmed,
    )?.[1],
    // "tell me about the X situation/story"
    /\btell me about\s+(.{2,60}?)(?:\s+(?:situation|story|news))?[?.!]*$/i.exec(
      trimmed,
    )?.[1],
    // "sports news", "AI news"
    /^(?:(?:what'?s|any|show me|give me|get me)\s+)?(?:some\s+)?(.{2,60}?)\s+news[?.!]*$/i.exec(
      trimmed,
    )?.[1],
  ];
  for (const raw of candidates) {
    if (raw === undefined) continue;
    const topic = cleanTopic(raw);
    if (
      topic !== null
      && !GENERIC_TOPICS.test(topic)
      // A pronoun is not a subject to search for. `detectMapIntent` already
      // refuses one for exactly this reason; the news path had not.
      && !ANAPHORA.test(topic)
    ) {
      return topic;
    }
  }
  return null;
}

function cleanTopic(raw: string): string | null {
  const topic = raw
    .replace(/^(?:the|some|any)\s+/i, "")
    .replace(/\s+/g, " ")
    .trim();
  return topic.length >= 2 ? topic : null;
}

/**
 * Any mention of the news subject. Deliberately broad: this runs on the
 * owner's own typed or spoken command, and the cost of a miss (the surface
 * does not come up when asked) is far worse than the cost of a false
 * positive (a read-only panel appears, dismissed with Escape).
 */
const NEWS_SUBJECT =
  /\b(?:news|headline|headlines|current events|world events|top stories|news briefing)\b/i;

/** "What's going on in the world", "anything happening today" — no noun. */
const WORLD_QUESTION =
  /\b(?:what'?s|what is|whats|anything)\b.*\b(?:happening|going on|new)\b|\b(?:happening|going on)\b.*\b(?:world|today)\b/i;

/**
 * Phrases that mention news but are clearly ABOUT something else rather than
 * a request to see it — these keep going to the conversational path.
 */
const NEWS_EXCLUSIONS: RegExp[] = [
  /\bnewsletter\b/i,
  /\bgood news\b/i,
  /\bbad news\b/i,
  /\bnews to me\b/i,
  /\bhacker news\b/i,
];

/**
 * True when the owner is asking to see or hear the news. Matches natural
 * phrasing anywhere in the utterance ("give me the news briefing", "what's
 * the latest news", "any headlines?", "catch me up on the news"), because
 * the owner should never have to learn a magic phrase.
 */
export function isNewsIntent(text: string): boolean {
  const trimmed = text.trim();
  if (trimmed === "") return false;
  if (NEWS_EXCLUSIONS.some((pattern) => pattern.test(trimmed))) return false;
  return NEWS_SUBJECT.test(trimmed) || WORLD_QUESTION.test(trimmed);
}

/**
 * Other stories in the live feed that are about the same thing.
 *
 * Deliberately a word-overlap match over the headlines Eevee already holds,
 * not a fresh search: the ambient feed is refreshed on its own schedule and
 * is the most current thing in the process, so "more coverage of this" should
 * come out of it rather than out of another network round trip that could
 * disagree with what is on screen.
 *
 * Returns fewer than asked for — or none — rather than padding with
 * unrelated headlines, because an "also see" panel that is not about the
 * story is worse than no panel.
 */
export function relatedArticles(
  ambient: AmbientHudSnapshot | null,
  title: string,
  limit = 3,
): AmbientNewsItem[] {
  if (ambient === null) return [];
  const wanted = significantWords(title);
  if (wanted.size === 0) return [];
  const scored = ambient.news.items
    .filter((item) => item.title !== title)
    .map((item) => {
      const words = significantWords(item.title);
      let overlap = 0;
      for (const word of wanted) if (words.has(word)) overlap += 1;
      return { item, overlap };
    })
    // Two shared significant words is the floor: one is coincidence between
    // any two headlines filed on the same day.
    .filter((entry) => entry.overlap >= 2)
    .sort((left, right) =>
      right.overlap - left.overlap
      || right.item.published_at_unix_ms - left.item.published_at_unix_ms);
  return scored.slice(0, limit).map((entry) => entry.item);
}

/** Lowercased words worth matching on — long enough to mean something. */
function significantWords(text: string): Set<string> {
  const stop = new Set([
    "the", "and", "for", "with", "from", "that", "this", "after", "over",
    "into", "says", "said", "will", "new", "how", "why", "what", "who",
    "amid", "more", "than", "its", "his", "her", "their", "was", "were",
    "are", "has", "have", "but", "not", "out", "you",
  ]);
  return new Set(
    text
      .toLowerCase()
      .split(/[^\p{L}\p{N}]+/u)
      .filter((word) => word.length > 3 && !stop.has(word)),
  );
}

/**
 * Ranked top stories from any headline list — the topic lookup returns raw
 * items and gets the same treatment as the general feed.
 */
export function topStoriesFromItems(
  items: readonly AmbientNewsItem[],
  cap = 3,
): TopStoryView[] {
  return freshestNewsItems(items, cap).map((item, index) => ({
    rank: index + 1,
    title: item.title,
    summary: item.summary,
    source: item.source,
    published_at_unix_ms: item.published_at_unix_ms,
    image_url: item.image_url,
    article_url: item.article_url,
  }));
}

/**
 * Asks the conversational engine to actually summarize the rundown — its own
 * words, its own wit — instead of reciting newsroom blurbs. The reply
 * contract is one line per story so the spoken track stays in lockstep with
 * the clips and articles on screen.
 */
export function buildRundownPrompt(
  stories: TopStoryView[],
  topic: string | null,
): string {
  const lines = stories.map(
    (story) =>
      `${story.rank}. [${story.source}] ${story.title}${
        story.summary.trim() !== "" ? ` — ${story.summary.trim()}` : ""
      }`,
  );
  // Some feeds (Google News in particular) hand over a description that is
  // just the headline echoed back, which the provider blanks rather than
  // repeat. The model has to be told when that has happened, or it fills the
  // gap with plausible-sounding detail it was never given.
  const headlineOnly = stories.filter((s) => s.summary.trim() === "").length;

  return [
    "Do not call tools. Reply with plain text only.",
    topic === null
      ? "You are voicing the owner's news rundown. Here are today's top stories, in order:"
      : `You are voicing the owner's news rundown about ${topic}. Here are the top stories, in order:`,
    ...lines,
    "",
    `Write one line per story — ${stories.length} of them, in the same order —`
      + " plus an opening line and a closing line. The format is at the bottom.",
    "Each story line is one to three spoken sentences, in your own words.",
    "",
    "What makes a line good:",
    // The defect being fixed: the old instruction asked only for "what is
    // actually happening and why it matters", which a model can satisfy with
    // an airy restatement of the headline. Density has to be demanded
    // explicitly and checkably.
    "- Every sentence carries something specific out of the material above: a"
      + " named person, place or organisation, a number, a date, a figure, or a"
      + " stated cause and effect. A sentence that would still be true with the"
      + " nouns swapped out is not worth speaking.",
    "- Lead with the thing that changed, not with the fact that a story exists.",
    "- Where the material supports it, give the comparison that makes the"
      + " number mean something — up from what, the third this month, the first"
      + " since when. Never invent one to have one.",
    "",
    "What disqualifies a line:",
    // Loosened with the voice rewrite: the ban was on transitions AS SUCH and
    // listed "meanwhile" among the offences, which put it at odds with the
    // rundown he asked for — that one uses "meanwhile" twice, as real hinges
    // between real subjects. The defect was never the connective word; it was
    // the empty announcement that carries no information ("next up", "let's
    // take a look at"). So: hinges are allowed and should be specific.
    "- EMPTY transitions — an announcement that a story is coming rather than"
      + " the story. No \"moving on\", \"next up\", \"in other news\", \"let's"
      + " take a look at\", \"turning to\". A hinge that carries a subject is"
      + " fine and often good (\"Meanwhile, in the South China Sea—\"); a"
      + " hinge that only carries a beat is not.",
    "- Restating the headline in different words. It is already on screen and"
      + " the owner can read.",
    "- Any fact not present in the material above. You are summarising what you"
      + " were given, not recalling what you know.",
    ...(headlineOnly > 0
      ? [
        `- ${headlineOnly} of these items came through with a headline and no`
          + " body text. For those, say only what the headline itself"
          + " supports and let the line be short. A thin line on a thin"
          + " source is honest; a padded one is a fabrication.",
      ]
      : []),
    "",
    // ── The voice ──────────────────────────────────────────────────────
    //
    // Rewritten 2026-08-08. This section used to read "Dry wit is welcome
    // when the material earns it — a single sharp clause, never a bit", and
    // ended "no preamble, no sign-off". The owner sent a JARVIS rundown he
    // wanted hers to sound like, and it breaks all three of those rules: it
    // opens ("Pulling up world news. Happy May 7th, sir. The world continues
    // to put on quite the show"), it closes ("shaping up to be another
    // absolute thrilling day on earth"), and the wit is the through-line
    // rather than a permitted garnish. His words: "their AIs sound so
    // fucking natural, so cool... mine doesn't."
    //
    // So the constraints that were about ACCURACY stay exactly as they are —
    // every fact still has to come out of the material above, and that is
    // the one thing the humour must never buy. What changed is everything
    // that was about RESTRAINT.
    "Your voice:",
    "- This is a monologue, not a list being read out. The lines are spoken"
      + " one after another with no announcer between them, so each one may"
      + " lean on the one before it.",
    "- Dry, amused, unimpressed. You are describing a world that keeps"
      + " producing this material, and you have seen a lot of it.",
    "- The joke rides ON the fact, never instead of it: state what happened,"
      + " then the half-clause that says what you think of it. \"Oil is down"
      + " on the Hormuz news, which is excellent for gas station owners"
      + " everywhere\" — the number is real and the aside is the colour.",
    "- Understatement over punchlines. Never explain the joke, never two in"
      + " one line, never one on a story about somebody's death or a"
      + " disaster with a body count. Those you play straight; the contrast"
      + " is what makes the rest land.",
    "",
    "Open with one line before the stories: name what you are pulling up,"
      + " greet him with the date, and set the tone for the day in a clause."
      + " Close with one line after them: a single wry summary of the whole"
      + " run. Neither is a story and neither may carry a fact that is not"
      + " above.",
    "",
    "Format your reply exactly like this and nothing else:",
    "OPEN: <the opening line>",
    ...stories.map((story) => `${story.rank}. <the line for story ${story.rank}>`),
    "CLOSE: <the closing line>",
    "",
    "No URLs. No headings. No sign-off after CLOSE.",
  ].join("\n");
}

/** A parsed rundown: the framing lines, and one line per story. */
export interface RundownReply {
  /** The line before the stories. Null when the model did not label one. */
  open: string | null;
  /** One per story, in order. */
  stories: string[];
  /** The line after them. Null when the model did not label one. */
  close: string | null;
}

/**
 * The reply, split into its opening, its stories and its close.
 *
 * Null when it does not cover every story — the caller falls back to newsroom
 * summaries rather than narrating a mismatched rundown, and a rundown whose
 * spoken lines have drifted out of step with the cards on screen is worse than
 * a plain one.
 *
 * The framing lines are OPTIONAL on the way in even though the prompt asks for
 * them: a model that ignores the format and returns bare lines still produces
 * a usable rundown, and losing the whole thing over a missing "OPEN:" would
 * trade the feature for the flourish.
 */
export function parseRundownReply(
  reply: string,
  count: number,
): RundownReply | null {
  let open: string | null = null;
  let close: string | null = null;
  const stories: string[] = [];
  for (const raw of reply.split("\n")) {
    const line = raw.trim();
    if (line === "") continue;
    const framing = /^(open|close)\s*:\s*(.+)$/iu.exec(line);
    if (framing) {
      const text = framing[2].trim();
      if (text === "") continue;
      if (framing[1].toLowerCase() === "open") open ??= text;
      else close ??= text;
      continue;
    }
    stories.push(line.replace(/^\s*(?:\d+[.)]\s*|[-•*]\s*)/u, "").trim());
  }
  const kept = stories.filter((line) => line !== "");
  if (kept.length < count) return null;
  return { open, stories: kept.slice(0, count), close };
}
