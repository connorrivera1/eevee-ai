// Wire contract for the ambient HUD data provider.
//
// The Rust side (`apps/desktop/src/ambient_hud.rs`) owns these shapes; this
// file mirrors its serde output exactly (snake_case, tagged statuses — the
// same conventions as MissionControlSnapshot in types.ts). Everything here is
// display-only, classified untrusted external content: it never becomes an
// instruction, a memory, or an input to any tool call.

export type AmbientSectionStatus =
  | { state: "live" }
  | { state: "stale"; last_success_unix_ms: number; reason: string }
  | { state: "offline"; reason: string };

export type AmbientInstrumentId = "sp500" | "dow" | "nasdaq" | "btc_usd";

export interface AmbientMarketInstrument {
  instrument_id: AmbientInstrumentId;
  label: string;
  source: string;
  currency: string;
  price: number;
  previous_close: number;
  change_percent: number;
  /** Intraday closes, oldest to newest, gaps removed. */
  series: number[];
  series_start_unix_ms: number;
  series_end_unix_ms: number;
  fetched_at_unix_ms: number;
}

export interface AmbientMarketSection {
  status: AmbientSectionStatus;
  instruments: AmbientMarketInstrument[];
}

export interface AmbientNewsItem {
  title: string;
  summary: string;
  source: string;
  published_at_unix_ms: number;
  fetched_at_unix_ms: number;
  /** The newsroom's own artwork for this story, when the feed carried one. */
  image_url?: string;
  /** The article itself, read from the feed's `<link>`; always http(s). */
  article_url?: string;
  /**
   * The article's text, when the desk publishes it in its feed.
   *
   * Already stripped of markup and length-bounded on the Rust side. Present
   * for NPR and Fox, absent for CBS and BBC — the story reader is built on
   * `summary`, which every feed sends, and treats this as the longer read.
   */
  body?: string;
  /**
   * A stable handle for this story, from its source and link. Refer to a
   * story by this rather than by pasting its headline — a headline is
   * untrusted external prose and gets edited between fetches.
   */
  story_id: string;
}

export interface AmbientNewsSection {
  status: AmbientSectionStatus;
  items: AmbientNewsItem[];
}

/**
 * Static description of the live media stream the pane may play. The stream
 * is public broadcast media played natively by WKWebView (no third-party
 * scripts); whether it is actually reachable is only known at play time, so
 * availability is the <video> element's own error state, not a fetched fact.
 */
export interface AmbientMediaSection {
  stream_url: string;
  stream_label: string;
  source: string;
}

export interface AmbientHudSnapshot {
  /** Monotonic per-process; the UI drops stale out-of-order payloads. */
  revision: number;
  generated_at_unix_ms: number;
  /** Constant classification marker carried on the wire on purpose. */
  trust: "untrusted_external";
  market: AmbientMarketSection;
  news: AmbientNewsSection;
  media: AmbientMediaSection;
}

export interface GeocodedPlace {
  name: string;
  admin1?: string;
  country?: string;
  country_code?: string;
  latitude: number;
  longitude: number;
  timezone?: string;
  population?: number;
}

export interface GeocodeResponse {
  query: string;
  source: string;
  fetched_at_unix_ms: number;
  places: GeocodedPlace[];
}

/** Footage found for a specific headline, so the pane shows that story. */
export interface StoryVideo {
  video_id: string;
  query: string;
  /**
   * The clip's own title, as the resolver reported it. Optional because an
   * older payload will not carry it, and because the resolver sometimes has
   * none — a panel must fall back rather than invent one.
   *
   * This exists so a panel can say what it is actually playing. Labelling it
   * with the headline that produced the search asserts the clip *is* the
   * story, and the relevance gate is one shared word, so that assertion is
   * regularly false.
   */
  title?: string;
  /** The uploading newsroom, as reported. `source` is a constant and cannot. */
  channel?: string;
  source: string;
  fetched_at_unix_ms: number;
  /**
   * A directly playable media URL. The pane plays this in a plain video
   * element; an embedded player refuses this app's non-web origin.
   */
  stream_url?: string;
}

export const FIND_STORY_VIDEO_COMMAND = "find_story_video";
/** Several clips for one subject, not just the single best match. */
export const FIND_STORY_VIDEOS_COMMAND = "find_story_videos";

/**
 * Whether the local resolver Eevee shells out to for footage is usable.
 *
 * Exists so the pane can distinguish "the tool is missing" from "the tool ran
 * and nothing matched". Both used to render as the same empty pane, which
 * made a broken install look like a quiet news day.
 */
export interface StoryVideoHealth {
  available: boolean;
  resolver_path?: string;
  version?: string;
  /** Present only when `available` is false, and specific about why. */
  reason?: string;
  checked_at_unix_ms: number;
}

export const STORY_VIDEO_HEALTH_COMMAND = "story_video_health";

/** A live news channel resolved to a directly playable stream. */
export interface ChannelStream {
  channel: string;
  stream_label: string;
  source: string;
  stream_url: string;
  resolved_via: string;
}

export const FIND_CHANNEL_STREAM_COMMAND = "find_channel_stream";
export const FIND_TOPIC_NEWS_COMMAND = "find_topic_news";

export const AMBIENT_HUD_EVENT = "eevee://ambient-hud";
export const AMBIENT_HUD_SNAPSHOT_COMMAND = "ambient_hud_snapshot";
export const GEOCODE_DESTINATION_COMMAND = "geocode_destination";
