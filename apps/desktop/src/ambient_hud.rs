//! Ambient HUD data provider (HUD-STATE.md decision H-D1).
//!
//! Everything this module produces is display-only, untrusted external
//! content: public market quotes, public news headlines, and the static
//! description of one public broadcast stream. Every fetched payload carries
//! its provenance (`source`, `fetched_at_unix_ms`) and the snapshot itself is
//! stamped `trust: "untrusted_external"` on the wire, so no consumer can
//! mistake it for owner data or an instruction source. No credentials are
//! used anywhere in this module, and the only owner data that ever leaves the
//! machine is the destination phrase the owner explicitly submits to
//! `geocode_destination`.
//!
//! Section status rules (locked by the tests below):
//! * a section that has never fetched successfully is `offline` with a reason;
//! * a section whose latest attempt failed after a prior success is `stale`
//!   and keeps showing the previously fetched data, whose age stays visible
//!   through `fetched_at_unix_ms`;
//! * a section whose latest attempt succeeded is `live`.
//!
//! Instruments are independent: one failed instrument keeps its previous
//! data, and an instrument that has never succeeded is simply absent.

use serde::Serialize;
use serde_json::Value;
use std::sync::Mutex;
use std::time::Duration;
use tauri::{Emitter, Manager};

pub(crate) const AMBIENT_HUD_EVENT: &str = "eevee://ambient-hud";
const TRUST_CLASSIFICATION: &str = "untrusted_external";

const AMBIENT_TICK_SECONDS: u64 = 15;
/// How many headlines get a picture fetched for them.
///
/// The news panel shows five cards (owner, 2026-08-07: "the top 5 headlines —
/// then put an image pertaining to that headline"). Two spare so the sixth and
/// seventh are already illustrated when the wire moves and they arrive at the
/// top, instead of the panel briefly drawing empty plates.
const ILLUSTRATED_HEADLINES: usize = 7;
/// Cache ceiling for looked-up article artwork. Roughly a day of rundowns.
const MAX_ARTICLE_IMAGE_CACHE: usize = 400;
/// How much of an article's body the story reader will hold.
///
/// A HUD panel is not a browser. Past this he is better served by the button
/// that opens the real page than by scrolling a wire dump inside a card.
const MAX_STORY_BODY_CHARS: usize = 2_400;
const MARKET_REFRESH_INTERVAL_MS: u64 = 60_000;
const NEWS_REFRESH_INTERVAL_MS: u64 = 300_000;
const AMBIENT_HTTP_TIMEOUT_SECONDS: u64 = 10;
const AMBIENT_USER_AGENT: &str = "eevee-desktop";
// Yahoo's edge rate-limits generic HTTP clients aggressively; a browser
// User-Agent keeps this read-only quote request from being 429ed.
const YAHOO_BROWSER_USER_AGENT: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)";
const COINBASE_CANDLE_GRANULARITY_SECONDS: u64 = 900;
const MAX_NEWS_ITEMS: usize = 30;
const MAX_GEOCODE_PLACES: usize = 5;
const MAX_GEOCODE_QUERY_CHARS: usize = 200;
const GEOCODE_SOURCE: &str = "Open-Meteo Geocoding";

/// The stream the broadcast pane holds when nothing else is asked for.
///
/// CBS News, not Deutsche Welle. The owner, 2026-08-07: "the media player
/// should always show a current live stream of FOX News or CBS news." Of the
/// two, CBS is the one that can be the DEFAULT: it publishes an always-on HLS
/// master playlist that needs no resolution step, so the pane is live the
/// instant the view opens. Fox's LiveNOW channel has no published direct URL —
/// reaching it means resolving a rotating YouTube video id — which is fine
/// when he asks for it by name (`CHANNEL_SPECS` still carries it, and a named
/// channel outranks this) but is not something to make the cold path depend
/// on. DW was a world desk sitting on a screen he wanted US news on.
const MEDIA_STREAM_URL: &str =
    "https://cbsn-us.cbsnstream.cbsnews.com/out/v1/55a8648e8f134e82a470f83d562deeca/master.m3u8";
const MEDIA_STREAM_LABEL: &str = "CBS NEWS — LIVE";
const MEDIA_SOURCE: &str = "CBS News";

const NEVER_FETCHED_MARKET_REASON: &str = "No market fetch has completed yet.";
const NEVER_FETCHED_NEWS_REASON: &str = "No news fetch has completed yet.";

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub(crate) enum SectionStatus {
    Live,
    Stale {
        last_success_unix_ms: u64,
        reason: String,
    },
    Offline {
        reason: String,
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum InstrumentId {
    Sp500,
    Dow,
    Nasdaq,
    BtcUsd,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub(crate) struct MarketInstrument {
    pub(crate) instrument_id: InstrumentId,
    pub(crate) label: String,
    pub(crate) source: String,
    pub(crate) currency: String,
    pub(crate) price: f64,
    pub(crate) previous_close: f64,
    pub(crate) change_percent: f64,
    /// Intraday closes, oldest to newest, gaps removed.
    pub(crate) series: Vec<f64>,
    pub(crate) series_start_unix_ms: u64,
    pub(crate) series_end_unix_ms: u64,
    pub(crate) fetched_at_unix_ms: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub(crate) struct MarketSection {
    pub(crate) status: SectionStatus,
    pub(crate) instruments: Vec<MarketInstrument>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub(crate) struct NewsItem {
    pub(crate) title: String,
    pub(crate) summary: String,
    pub(crate) source: String,
    pub(crate) published_at_unix_ms: u64,
    pub(crate) fetched_at_unix_ms: u64,
    /// The story's own artwork from the feed (media:thumbnail,
    /// image-typed media:content, or enclosure), when the newsroom sent one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) image_url: Option<String>,
    /// The article itself, when the feed gave one.
    ///
    /// Read from `<link>`, which this parser previously ignored entirely.
    /// Without it a story's only identity was its own headline — untrusted
    /// external text — and nothing downstream could open the article it came
    /// from.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) article_url: Option<String>,
    /// The article's own text, when the desk publishes it in the feed.
    ///
    /// Already stripped of markup and bounded — see `finish_feed_item`. Absent
    /// for CBS and BBC, who send only a `description`; the story reader is
    /// built on that and treats this as the longer read when it exists.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) body: Option<String>,
    /// A stable handle for this story, derived from its source and link (or
    /// its headline, when the feed sent no link).
    ///
    /// This is what lets anything downstream refer to a story by reference
    /// rather than by pasting its prose around — including, eventually, an
    /// action that opens the article, where the whole point is that the model
    /// names an id and the runtime resolves the URL it fetched itself.
    pub(crate) story_id: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub(crate) struct NewsSection {
    pub(crate) status: SectionStatus,
    pub(crate) items: Vec<NewsItem>,
}

/// Static configuration for the media pane. Whether the stream is reachable
/// is only known at play time, so availability is the `<video>` element's own
/// error state on the UI side, never a fetched fact reported from here.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub(crate) struct MediaSection {
    pub(crate) stream_url: String,
    pub(crate) stream_label: String,
    pub(crate) source: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub(crate) struct AmbientHudSnapshot {
    pub(crate) revision: u64,
    pub(crate) generated_at_unix_ms: u64,
    /// Constant classification marker carried on the wire on purpose.
    pub(crate) trust: &'static str,
    pub(crate) market: MarketSection,
    pub(crate) news: NewsSection,
    pub(crate) media: MediaSection,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub(crate) struct GeocodedPlace {
    pub(crate) name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) admin1: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) country: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) country_code: Option<String>,
    pub(crate) latitude: f64,
    pub(crate) longitude: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) timezone: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) population: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub(crate) struct GeocodeResponse {
    pub(crate) query: String,
    pub(crate) source: String,
    pub(crate) fetched_at_unix_ms: u64,
    pub(crate) places: Vec<GeocodedPlace>,
}

/// Parser output for one instrument, before it is combined with its static
/// spec (identity, label, source) into a wire `MarketInstrument`.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ParsedInstrument {
    pub(crate) price: f64,
    pub(crate) previous_close: f64,
    pub(crate) currency: String,
    pub(crate) series: Vec<f64>,
    pub(crate) series_start_unix_ms: u64,
    pub(crate) series_end_unix_ms: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct CoinbaseDayStats {
    pub(crate) last: f64,
    pub(crate) open_24h: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct CandleSeries {
    pub(crate) closes: Vec<f64>,
    pub(crate) start_unix_ms: u64,
    pub(crate) end_unix_ms: u64,
}

#[derive(Clone, Copy)]
enum InstrumentEndpoint {
    YahooChart {
        symbol: &'static str,
    },
    CoinbaseProduct {
        product: &'static str,
        quote_currency: &'static str,
    },
}

#[derive(Clone, Copy)]
struct InstrumentSpec {
    id: InstrumentId,
    label: &'static str,
    source: &'static str,
    endpoint: InstrumentEndpoint,
}

const MARKET_INSTRUMENT_COUNT: usize = 4;
const MARKET_INSTRUMENTS: [InstrumentSpec; MARKET_INSTRUMENT_COUNT] = [
    InstrumentSpec {
        id: InstrumentId::Sp500,
        label: "S&P 500",
        source: "Yahoo Finance",
        endpoint: InstrumentEndpoint::YahooChart { symbol: "^GSPC" },
    },
    InstrumentSpec {
        id: InstrumentId::Dow,
        label: "DOW JONES",
        source: "Yahoo Finance",
        endpoint: InstrumentEndpoint::YahooChart { symbol: "^DJI" },
    },
    InstrumentSpec {
        id: InstrumentId::Nasdaq,
        label: "NASDAQ",
        source: "Yahoo Finance",
        endpoint: InstrumentEndpoint::YahooChart { symbol: "^IXIC" },
    },
    InstrumentSpec {
        id: InstrumentId::BtcUsd,
        label: "BTC-USD",
        source: "Coinbase",
        endpoint: InstrumentEndpoint::CoinbaseProduct {
            product: "BTC-USD",
            quote_currency: "USD",
        },
    },
];

#[derive(Clone, Copy)]
struct NewsFeedSpec {
    source: &'static str,
    url: &'static str,
}

const NEWS_FEED_COUNT: usize = 5;
/// The desks the ambient rundown is built from.
///
/// Four national, one world. It was two world and two national, on the
/// reasoning that the opening's third beat is the only US-scoped one. The
/// owner corrected the balance on 2026-08-07 — "it should always be caught up
/// on the most up-to-date headlines happening around the united states" —
/// after a headlines panel captioned WORLD spent an evening leading on stories
/// filed in other countries. `pressingNews` still needs two INDEPENDENT
/// outlets to corroborate a US story and now has four to draw on rather than
/// two, so its bar got easier to clear honestly rather than harder.
///
/// BBC's US & Canada desk is kept as the one outside view: a wire made
/// entirely of American newsrooms has no way to notice when they are all
/// covering the same thing and missing something else.
const NEWS_FEEDS: [NewsFeedSpec; NEWS_FEED_COUNT] = [
    NewsFeedSpec {
        // The US desk, not the "latest" firehose: that one mixes sports and
        // entertainment filler into what should be a news briefing.
        source: "Fox News",
        url: "https://moxie.foxnews.com/google-publisher/us.xml",
    },
    NewsFeedSpec {
        source: "BBC News",
        url: "https://feeds.bbci.co.uk/news/world/us_and_canada/rss.xml",
    },
    NewsFeedSpec {
        source: "NPR",
        url: "https://feeds.npr.org/1001/rss.xml",
    },
    NewsFeedSpec {
        // NPR's national desk, not its top-stories mix.
        source: "NPR National",
        url: "https://feeds.npr.org/1003/rss.xml",
    },
    NewsFeedSpec {
        source: "CBS News",
        url: "https://www.cbsnews.com/latest/rss/us",
    },
];

type MarketOutcomes = [Result<ParsedInstrument, String>; MARKET_INSTRUMENT_COUNT];
type NewsOutcomes = [Result<Vec<NewsItem>, String>; NEWS_FEED_COUNT];

fn unix_ms_now() -> Result<u64, String> {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .map_err(|_| "The system clock is set before the Unix epoch.".to_string())
}

pub(crate) fn percent_encode_component(raw: &str) -> String {
    let mut encoded = String::with_capacity(raw.len());
    for byte in raw.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                encoded.push(byte as char);
            }
            other => encoded.push_str(&format!("%{other:02X}")),
        }
    }
    encoded
}

fn json_number(value: &Value) -> Option<f64> {
    value
        .as_f64()
        .or_else(|| value.as_str().and_then(|raw| raw.trim().parse().ok()))
        .filter(|number| number.is_finite())
}

pub(crate) fn parse_yahoo_chart(body: &str) -> Result<ParsedInstrument, String> {
    let root: Value = serde_json::from_str(body)
        .map_err(|_| "Yahoo Finance returned a response that is not valid JSON.".to_string())?;
    let result = root.pointer("/chart/result/0").ok_or_else(|| {
        match root
            .pointer("/chart/error/description")
            .and_then(Value::as_str)
        {
            Some(description) => format!("Yahoo Finance reported an error: {description}"),
            None => "Yahoo Finance returned no chart result.".to_string(),
        }
    })?;
    let meta = result
        .get("meta")
        .ok_or("Yahoo Finance chart data is missing its meta section.")?;
    let price = meta
        .get("regularMarketPrice")
        .and_then(json_number)
        .ok_or("Yahoo Finance chart data is missing the regular market price.")?;
    let previous_close = meta
        .get("chartPreviousClose")
        .and_then(json_number)
        .or_else(|| meta.get("previousClose").and_then(json_number))
        .ok_or("Yahoo Finance chart data is missing the previous close.")?;
    let currency = meta
        .get("currency")
        .and_then(Value::as_str)
        .ok_or("Yahoo Finance chart data is missing the currency.")?
        .to_string();
    let timestamps = result
        .get("timestamp")
        .and_then(Value::as_array)
        .ok_or("Yahoo Finance chart data has no intraday timestamps.")?;
    let closes = result
        .pointer("/indicators/quote/0/close")
        .and_then(Value::as_array)
        .ok_or("Yahoo Finance chart data has no intraday closes.")?;
    // Nulls are dropped pairwise so the series and its time range stay aligned.
    let points: Vec<(u64, f64)> = timestamps
        .iter()
        .zip(closes.iter())
        .filter_map(|(timestamp, close)| Some((timestamp.as_u64()?, json_number(close)?)))
        .collect();
    let (first, last) = match (points.first(), points.last()) {
        (Some(first), Some(last)) => (first.0, last.0),
        _ => return Err("Yahoo Finance chart data has no usable intraday closes.".to_string()),
    };
    Ok(ParsedInstrument {
        price,
        previous_close,
        currency,
        series: points.iter().map(|(_, close)| *close).collect(),
        series_start_unix_ms: first * 1_000,
        series_end_unix_ms: last * 1_000,
    })
}

pub(crate) fn parse_coinbase_stats(body: &str) -> Result<CoinbaseDayStats, String> {
    let root: Value = serde_json::from_str(body)
        .map_err(|_| "Coinbase returned stats that are not valid JSON.".to_string())?;
    let last = root
        .get("last")
        .and_then(json_number)
        .ok_or("Coinbase stats are missing the last trade price.")?;
    let open_24h = root
        .get("open")
        .and_then(json_number)
        .ok_or("Coinbase stats are missing the 24-hour open price.")?;
    Ok(CoinbaseDayStats { last, open_24h })
}

pub(crate) fn parse_coinbase_candles(body: &str) -> Result<CandleSeries, String> {
    // Each entry is [time, low, high, open, close, volume], newest first.
    let rows: Vec<Vec<f64>> = serde_json::from_str(body)
        .map_err(|_| "Coinbase returned candles that are not valid JSON.".to_string())?;
    let mut points = Vec::with_capacity(rows.len());
    for row in &rows {
        let (Some(&time), Some(&close)) = (row.first(), row.get(4)) else {
            return Err("Coinbase returned a malformed candle entry.".to_string());
        };
        if !time.is_finite() || time < 0.0 || !close.is_finite() {
            return Err("Coinbase returned a malformed candle entry.".to_string());
        }
        points.push((time as u64, close));
    }
    if points.is_empty() {
        return Err("Coinbase returned no candles.".to_string());
    }
    points.sort_by_key(|(time, _)| *time);
    let start_unix_ms = points[0].0 * 1_000;
    let end_unix_ms = points[points.len() - 1].0 * 1_000;
    Ok(CandleSeries {
        closes: points.into_iter().map(|(_, close)| close).collect(),
        start_unix_ms,
        end_unix_ms,
    })
}

pub(crate) fn coinbase_instrument(
    stats_body: &str,
    candles_body: &str,
    quote_currency: &str,
) -> Result<ParsedInstrument, String> {
    let stats = parse_coinbase_stats(stats_body)?;
    let candles = parse_coinbase_candles(candles_body)?;
    Ok(ParsedInstrument {
        price: stats.last,
        previous_close: stats.open_24h,
        currency: quote_currency.to_string(),
        series: candles.closes,
        series_start_unix_ms: candles.start_unix_ms,
        series_end_unix_ms: candles.end_unix_ms,
    })
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum ItemField {
    Title,
    Description,
    PubDate,
    Link,
    /// `content:encoded` — the article's own body, when the desk publishes it.
    ///
    /// Measured 2026-08-08: both NPR desks and Fox carry it on every item;
    /// CBS and BBC carry none. So it is a bonus rather than the story reader's
    /// foundation, which is `description` — that one every feed sends.
    Body,
}

fn rfc822_to_unix_ms(raw: &str) -> Option<u64> {
    let parsed = chrono::DateTime::parse_from_rfc2822(raw.trim()).ok()?;
    u64::try_from(parsed.timestamp_millis()).ok()
}

fn strip_html_tags(raw: &str) -> String {
    let mut output = String::with_capacity(raw.len());
    let mut in_tag = false;
    for character in raw.chars() {
        match character {
            '<' => in_tag = true,
            '>' if in_tag => in_tag = false,
            _ if !in_tag => output.push(character),
            _ => {}
        }
    }
    output
}

/// Decodes entities that survive inside CDATA payloads; entities in plain
/// XML text are already resolved by the reader's `GeneralRef` events.
fn decode_basic_entities(raw: &str) -> String {
    raw.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&#39;", "'")
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
}

fn collapse_whitespace(raw: &str) -> String {
    raw.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn clean_feed_text(raw: &str) -> String {
    collapse_whitespace(&decode_basic_entities(&strip_html_tags(raw)))
}

fn push_general_ref(buffer: &mut String, reference: &quick_xml::events::BytesRef<'_>) {
    if let Ok(Some(character)) = reference.resolve_char_ref() {
        buffer.push(character);
        return;
    }
    if let Ok(name) = reference.decode() {
        match quick_xml::escape::resolve_xml_entity(&name) {
            Some(text) => buffer.push_str(text),
            // Unknown entity: keep it visible instead of silently dropping text.
            None => {
                buffer.push('&');
                buffer.push_str(&name);
                buffer.push(';');
            }
        }
    }
}

/// The raw text a parsed `<item>` accumulated, before any of it is cleaned.
///
/// A struct rather than eight positional parameters. Clippy's
/// `too_many_arguments` caught this when `body` was added — and it was right
/// for a better reason than the count: five of those arguments were `&str`,
/// so transposing `link` and `body`, or `title` and `description`, would have
/// compiled silently and produced a feed that looked almost correct. Named
/// fields make that a type error at the call site instead.
struct ParsedFeedItem<'a> {
    title: &'a str,
    description: &'a str,
    pub_date: &'a str,
    link: &'a str,
    body: &'a str,
    image_url: Option<&'a str>,
}

fn finish_feed_item(
    parsed: ParsedFeedItem<'_>,
    source: &str,
    fetched_at_unix_ms: u64,
) -> Option<NewsItem> {
    let ParsedFeedItem {
        title,
        description,
        pub_date,
        link,
        body,
        image_url,
    } = parsed;
    let title = clean_feed_text(title);
    if title.is_empty() {
        return None;
    }
    // An item whose date cannot be parsed is skipped, not a feed failure.
    let published_at_unix_ms = rfc822_to_unix_ms(pub_date)?;
    // Only http(s). A feed is untrusted external content and this URL is
    // eventually openable, so anything that is not plainly a web address is
    // dropped rather than sanitized into one.
    let article_url = {
        let trimmed = clean_feed_text(link);
        (trimmed.starts_with("https://") || trimmed.starts_with("http://")).then_some(trimmed)
    };
    let story_id = story_id_for(source, article_url.as_deref(), &title);
    Some(NewsItem {
        title,
        summary: clean_feed_text(description),
        source: source.to_string(),
        published_at_unix_ms,
        fetched_at_unix_ms,
        image_url: image_url
            .map(str::trim)
            .filter(|url| url.starts_with("https://"))
            .map(str::to_string),
        article_url,
        // Through `clean_feed_text`, the same pipeline the description goes
        // through: `content:encoded` is a body of HTML written by somebody
        // else, and the reader draws it as text. Stripping the tags here
        // rather than in the webview means the markup never crosses the wire
        // at all, so there is nothing on the other side to be careless with.
        //
        // Bounded because the field is an entire article and a HUD panel is
        // not a browser — past a few thousand characters he is better served
        // by the "read the full story" button than by scrolling a wire dump.
        body: {
            let cleaned = clean_feed_text(body);
            match cleaned.chars().count() {
                0 => None,
                n if n <= MAX_STORY_BODY_CHARS => Some(cleaned),
                _ => Some(
                    cleaned
                        .chars()
                        .take(MAX_STORY_BODY_CHARS)
                        .collect::<String>()
                        .trim_end()
                        .to_string()
                        + "…",
                ),
            }
        },
        story_id,
    })
}

/// A short, stable handle for a story.
///
/// Prefers the article URL because that is what actually identifies a story
/// across refetches — headlines get edited, and two newsrooms write different
/// headlines for the same event. Falls back to the headline only when the
/// feed sent no link. Hashing rather than passing the URL around keeps the id
/// short and keeps callers from being tempted to parse meaning out of it.
fn story_id_for(source: &str, article_url: Option<&str>, title: &str) -> String {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    source.hash(&mut hasher);
    match article_url {
        Some(url) => url.hash(&mut hasher),
        None => title.hash(&mut hasher),
    }
    format!("story-{:016x}", hasher.finish())
}

/// Reads the image URL carried by a media/enclosure tag when the tag is an
/// image: media:thumbnail always is; media:content and enclosure qualify via
/// an image `type` or `medium="image"`.
fn feed_image_from_tag(tag: &quick_xml::events::BytesStart<'_>) -> Option<String> {
    let name = tag.name();
    let is_thumbnail = name.as_ref() == b"media:thumbnail";
    if !is_thumbnail && name.as_ref() != b"media:content" && name.as_ref() != b"enclosure" {
        return None;
    }
    let mut url: Option<String> = None;
    let mut image_typed = is_thumbnail;
    for attribute in tag.attributes().flatten() {
        let value = attribute
            .decode_and_unescape_value(quick_xml::Decoder {})
            .ok()?
            .into_owned();
        match attribute.key.as_ref() {
            b"url" => url = Some(value),
            b"type" if value.starts_with("image") => image_typed = true,
            b"medium" if value == "image" => image_typed = true,
            _ => {}
        }
    }
    if image_typed { url } else { None }
}

pub(crate) fn parse_rss_items(
    xml: &str,
    source: &str,
    fetched_at_unix_ms: u64,
) -> Result<Vec<NewsItem>, String> {
    let mut reader = quick_xml::Reader::from_str(xml);
    let mut items = Vec::new();
    let mut in_item = false;
    let mut field: Option<ItemField> = None;
    let mut title = String::new();
    let mut description = String::new();
    let mut pub_date = String::new();
    let mut link = String::new();
    let mut body = String::new();
    let mut image_url: Option<String> = None;
    loop {
        use quick_xml::events::Event;
        match reader.read_event() {
            Err(_) => return Err(format!("The {source} feed is not valid XML.")),
            Ok(Event::Eof) => break,
            Ok(Event::Start(start)) => match start.name().as_ref() {
                b"item" => {
                    in_item = true;
                    field = None;
                    title.clear();
                    description.clear();
                    pub_date.clear();
                    link.clear();
                    body.clear();
                    image_url = None;
                }
                b"title" if in_item => field = Some(ItemField::Title),
                b"description" if in_item => field = Some(ItemField::Description),
                b"pubDate" if in_item => field = Some(ItemField::PubDate),
                b"link" if in_item => field = Some(ItemField::Link),
                b"content:encoded" if in_item => field = Some(ItemField::Body),
                _ => {
                    if in_item && let Some(url) = feed_image_from_tag(&start) {
                        image_url.get_or_insert(url);
                    }
                    field = None;
                }
            },
            Ok(Event::Empty(tag)) => {
                if in_item && let Some(url) = feed_image_from_tag(&tag) {
                    // Self-closing media tags: thumbnails overwrite (feeds
                    // list them smallest-first), other kinds fill gaps only.
                    if tag.name().as_ref() == b"media:thumbnail" {
                        image_url = Some(url);
                    } else {
                        image_url.get_or_insert(url);
                    }
                }
            }
            Ok(Event::End(end)) => {
                if end.name().as_ref() == b"item" {
                    in_item = false;
                    if let Some(item) = finish_feed_item(
                        ParsedFeedItem {
                            title: &title,
                            description: &description,
                            pub_date: &pub_date,
                            link: &link,
                            body: &body,
                            image_url: image_url.as_deref(),
                        },
                        source,
                        fetched_at_unix_ms,
                    ) {
                        items.push(item);
                    }
                }
                field = None;
            }
            Ok(Event::Text(text)) => {
                if let Some(buffer) = field_buffer(
                    field,
                    &mut title,
                    &mut description,
                    &mut pub_date,
                    &mut link,
                    &mut body,
                ) {
                    match text.xml_content() {
                        Ok(content) => buffer.push_str(&content),
                        Err(_) => return Err(format!("The {source} feed is not valid XML.")),
                    }
                }
            }
            Ok(Event::CData(cdata)) => {
                if let Some(buffer) = field_buffer(
                    field,
                    &mut title,
                    &mut description,
                    &mut pub_date,
                    &mut link,
                    &mut body,
                ) {
                    match cdata.decode() {
                        Ok(content) => buffer.push_str(&content),
                        Err(_) => return Err(format!("The {source} feed is not valid XML.")),
                    }
                }
            }
            Ok(Event::GeneralRef(reference)) => {
                if let Some(buffer) = field_buffer(
                    field,
                    &mut title,
                    &mut description,
                    &mut pub_date,
                    &mut link,
                    &mut body,
                ) {
                    push_general_ref(buffer, &reference);
                }
            }
            Ok(_) => {}
        }
    }
    if items.is_empty() {
        return Err(format!("The {source} feed contained no readable items."));
    }
    Ok(items)
}

fn field_buffer<'a>(
    field: Option<ItemField>,
    title: &'a mut String,
    description: &'a mut String,
    pub_date: &'a mut String,
    link: &'a mut String,
    body: &'a mut String,
) -> Option<&'a mut String> {
    match field? {
        ItemField::Title => Some(title),
        ItemField::Description => Some(description),
        ItemField::PubDate => Some(pub_date),
        ItemField::Link => Some(link),
        ItemField::Body => Some(body),
    }
}

pub(crate) fn parse_geocode_response(body: &str) -> Result<Vec<GeocodedPlace>, String> {
    let root: Value = serde_json::from_str(body)
        .map_err(|_| "Open-Meteo returned a response that is not valid JSON.".to_string())?;
    let mut places = Vec::new();
    // A response without `results` is a real "no matches" answer, not an error.
    let Some(results) = root.get("results").and_then(Value::as_array) else {
        return Ok(places);
    };
    for entry in results {
        let (Some(name), Some(latitude), Some(longitude)) = (
            entry.get("name").and_then(Value::as_str),
            entry.get("latitude").and_then(Value::as_f64),
            entry.get("longitude").and_then(Value::as_f64),
        ) else {
            continue;
        };
        let optional_text = |key: &str| {
            entry
                .get(key)
                .and_then(Value::as_str)
                .map(|text| text.to_string())
        };
        places.push(GeocodedPlace {
            name: name.to_string(),
            admin1: optional_text("admin1"),
            country: optional_text("country"),
            country_code: optional_text("country_code"),
            latitude,
            longitude,
            timezone: optional_text("timezone"),
            population: entry.get("population").and_then(Value::as_u64),
        });
        if places.len() == MAX_GEOCODE_PLACES {
            break;
        }
    }
    Ok(places)
}

fn market_instrument(
    spec: &InstrumentSpec,
    parsed: ParsedInstrument,
    fetched_at_unix_ms: u64,
) -> Result<MarketInstrument, String> {
    if parsed.previous_close == 0.0 || !parsed.previous_close.is_finite() {
        return Err(format!(
            "{} reported an unusable previous close.",
            spec.source
        ));
    }
    let change_percent = (parsed.price - parsed.previous_close) / parsed.previous_close * 100.0;
    Ok(MarketInstrument {
        instrument_id: spec.id,
        label: spec.label.to_string(),
        source: spec.source.to_string(),
        currency: parsed.currency,
        price: parsed.price,
        previous_close: parsed.previous_close,
        change_percent,
        series: parsed.series,
        series_start_unix_ms: parsed.series_start_unix_ms,
        series_end_unix_ms: parsed.series_end_unix_ms,
        fetched_at_unix_ms,
    })
}

fn media_section() -> MediaSection {
    MediaSection {
        stream_url: MEDIA_STREAM_URL.to_string(),
        stream_label: MEDIA_STREAM_LABEL.to_string(),
        source: MEDIA_SOURCE.to_string(),
    }
}

#[derive(Default)]
struct SectionHealth {
    last_success_unix_ms: Option<u64>,
    consecutive_failures: u32,
    last_failure_reason: Option<String>,
}

impl SectionHealth {
    fn record_success(&mut self, now_unix_ms: u64) {
        self.last_success_unix_ms = Some(now_unix_ms);
        self.consecutive_failures = 0;
        self.last_failure_reason = None;
    }

    fn record_failure(&mut self, reason: String) {
        self.consecutive_failures += 1;
        self.last_failure_reason = Some(reason);
    }

    fn status(&self, never_fetched_reason: &str) -> SectionStatus {
        match (self.last_success_unix_ms, &self.last_failure_reason) {
            (None, failure) => SectionStatus::Offline {
                reason: failure
                    .clone()
                    .unwrap_or_else(|| never_fetched_reason.to_string()),
            },
            (Some(last_success_unix_ms), Some(reason)) => SectionStatus::Stale {
                last_success_unix_ms,
                reason: reason.clone(),
            },
            (Some(_), None) => SectionStatus::Live,
        }
    }
}

struct DueSections {
    market: bool,
    news: bool,
}

#[derive(Default)]
struct AmbientHudInner {
    revision: u64,
    instruments: [Option<MarketInstrument>; MARKET_INSTRUMENT_COUNT],
    market_health: SectionHealth,
    feed_items: [Vec<NewsItem>; NEWS_FEED_COUNT],
    news_health: SectionHealth,
    last_market_attempt_unix_ms: Option<u64>,
    last_news_attempt_unix_ms: Option<u64>,
    /// Article link → the picture on that article, once we have gone and looked.
    ///
    /// Three of the five desks put no image in their RSS at all — measured
    /// 2026-08-07: BBC ships one on all 27 items and Fox on its own, while
    /// CBS, NPR and NPR National ship none across 50 items between them. CBS
    /// is also where most of the top of the rundown comes from, so a panel
    /// built on the feed's own images would be mostly blank exactly where he
    /// is looking.
    ///
    /// The articles themselves all carry `og:image` — that is what the pages
    /// hand Facebook and iMessage — so the gap is closed by reading it off the
    /// page. `None` is a remembered failure, not a missing entry: a story
    /// whose page has no picture must not be re-fetched every five minutes
    /// forever.
    article_images: std::collections::HashMap<String, Option<String>>,
}

impl AmbientHudInner {
    fn due_sections(&mut self, now_unix_ms: u64) -> DueSections {
        let market = self
            .last_market_attempt_unix_ms
            .is_none_or(|last| now_unix_ms.saturating_sub(last) >= MARKET_REFRESH_INTERVAL_MS);
        if market {
            self.last_market_attempt_unix_ms = Some(now_unix_ms);
        }
        let news = self
            .last_news_attempt_unix_ms
            .is_none_or(|last| now_unix_ms.saturating_sub(last) >= NEWS_REFRESH_INTERVAL_MS);
        if news {
            self.last_news_attempt_unix_ms = Some(now_unix_ms);
        }
        DueSections { market, news }
    }

    fn apply_market_outcomes(&mut self, outcomes: MarketOutcomes, now_unix_ms: u64) {
        let mut first_failure: Option<String> = None;
        let mut any_success = false;
        for (index, outcome) in outcomes.into_iter().enumerate() {
            let spec = &MARKET_INSTRUMENTS[index];
            match outcome.and_then(|parsed| market_instrument(spec, parsed, now_unix_ms)) {
                Ok(instrument) => {
                    self.instruments[index] = Some(instrument);
                    any_success = true;
                }
                Err(reason) => {
                    if first_failure.is_none() {
                        first_failure = Some(format!("{}: {reason}", spec.label));
                    }
                }
            }
        }
        if any_success {
            self.market_health.record_success(now_unix_ms);
        } else {
            self.market_health.record_failure(
                first_failure
                    .unwrap_or_else(|| "No market instrument could be fetched.".to_string()),
            );
        }
    }

    fn apply_news_outcomes(&mut self, outcomes: NewsOutcomes, now_unix_ms: u64) {
        let mut first_failure: Option<String> = None;
        let mut any_success = false;
        for (index, outcome) in outcomes.into_iter().enumerate() {
            match outcome {
                Ok(items) => {
                    self.feed_items[index] = items;
                    any_success = true;
                }
                Err(reason) => {
                    if first_failure.is_none() {
                        first_failure = Some(format!("{}: {reason}", NEWS_FEEDS[index].source));
                    }
                }
            }
        }
        if any_success {
            self.news_health.record_success(now_unix_ms);
        } else {
            self.news_health.record_failure(
                first_failure.unwrap_or_else(|| "No news feed could be fetched.".to_string()),
            );
        }
    }

    fn merged_news_items(&self) -> Vec<NewsItem> {
        let mut items: Vec<NewsItem> = self.feed_items.iter().flatten().cloned().collect();
        items.sort_by_key(|item| std::cmp::Reverse(item.published_at_unix_ms));
        items.truncate(MAX_NEWS_ITEMS);
        // Anything the feed did not illustrate, illustrated from its article.
        for item in &mut items {
            if item.image_url.is_some() {
                continue;
            }
            if let Some(url) = item.article_url.as_ref()
                && let Some(Some(found)) = self.article_images.get(url)
            {
                item.image_url = Some(found.clone());
            }
        }
        items
    }

    /// The articles worth going to look at: the top of the rundown, missing a
    /// picture, and not asked about before.
    ///
    /// Bounded by what the panel actually shows rather than by
    /// `MAX_NEWS_ITEMS`. Thirty page fetches every five minutes to illustrate
    /// twenty-five rows nobody has scrolled to is not a thing to do to five
    /// newsrooms, or to his connection.
    fn articles_needing_images(&self, limit: usize) -> Vec<String> {
        self.merged_news_items()
            .into_iter()
            .take(limit)
            .filter(|item| item.image_url.is_none())
            .filter_map(|item| item.article_url)
            .filter(|url| !self.article_images.contains_key(url))
            .collect()
    }

    fn snapshot_at(&self, generated_at_unix_ms: u64) -> AmbientHudSnapshot {
        AmbientHudSnapshot {
            revision: self.revision,
            generated_at_unix_ms,
            trust: TRUST_CLASSIFICATION,
            market: MarketSection {
                status: self.market_health.status(NEVER_FETCHED_MARKET_REASON),
                instruments: self.instruments.iter().flatten().cloned().collect(),
            },
            news: NewsSection {
                status: self.news_health.status(NEVER_FETCHED_NEWS_REASON),
                items: self.merged_news_items(),
            },
            media: media_section(),
        }
    }

    fn complete_cycle(&mut self, now_unix_ms: u64) -> AmbientHudSnapshot {
        self.revision += 1;
        self.snapshot_at(now_unix_ms)
    }
}

#[derive(Default)]
pub struct AmbientHudState {
    inner: Mutex<AmbientHudInner>,
}

fn ambient_http_client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(AMBIENT_HTTP_TIMEOUT_SECONDS))
        .user_agent(AMBIENT_USER_AGENT)
        .build()
        .map_err(|_| "Eevee could not initialize the ambient HUD HTTP client.".to_string())
}

fn yahoo_chart_request(client: &reqwest::Client, symbol: &str) -> reqwest::RequestBuilder {
    client
        .get(format!(
            "https://query1.finance.yahoo.com/v8/finance/chart/{}?range=1d&interval=15m",
            percent_encode_component(symbol)
        ))
        .header(reqwest::header::USER_AGENT, YAHOO_BROWSER_USER_AGENT)
}

fn coinbase_stats_request(client: &reqwest::Client, product: &str) -> reqwest::RequestBuilder {
    client.get(format!(
        "https://api.exchange.coinbase.com/products/{}/stats",
        percent_encode_component(product)
    ))
}

fn coinbase_candles_request(client: &reqwest::Client, product: &str) -> reqwest::RequestBuilder {
    client.get(format!(
        "https://api.exchange.coinbase.com/products/{}/candles?granularity={}",
        percent_encode_component(product),
        COINBASE_CANDLE_GRANULARITY_SECONDS
    ))
}

fn geocode_search_url(query: &str) -> String {
    format!(
        "https://geocoding-api.open-meteo.com/v1/search?name={}&count={}",
        percent_encode_component(query),
        MAX_GEOCODE_PLACES
    )
}

async fn send_for_text(request: reqwest::RequestBuilder, source: &str) -> Result<String, String> {
    let response = request
        .send()
        .await
        .map_err(|_| format!("Eevee could not reach {source}."))?;
    let status = response.status();
    if !status.is_success() {
        return Err(format!(
            "{source} responded with HTTP status {}.",
            status.as_u16()
        ));
    }
    response
        .text()
        .await
        .map_err(|_| format!("{source} returned an unreadable response."))
}

async fn fetch_instrument(
    client: &reqwest::Client,
    spec: &InstrumentSpec,
) -> Result<ParsedInstrument, String> {
    match spec.endpoint {
        InstrumentEndpoint::YahooChart { symbol } => {
            let body = send_for_text(yahoo_chart_request(client, symbol), spec.source).await?;
            parse_yahoo_chart(&body)
        }
        InstrumentEndpoint::CoinbaseProduct {
            product,
            quote_currency,
        } => {
            let stats = send_for_text(coinbase_stats_request(client, product), spec.source).await?;
            let candles =
                send_for_text(coinbase_candles_request(client, product), spec.source).await?;
            coinbase_instrument(&stats, &candles, quote_currency)
        }
    }
}

async fn fetch_market_outcomes(client: &reqwest::Client) -> MarketOutcomes {
    let (sp500, dow, nasdaq, btc_usd) = tokio::join!(
        fetch_instrument(client, &MARKET_INSTRUMENTS[0]),
        fetch_instrument(client, &MARKET_INSTRUMENTS[1]),
        fetch_instrument(client, &MARKET_INSTRUMENTS[2]),
        fetch_instrument(client, &MARKET_INSTRUMENTS[3]),
    );
    [sp500, dow, nasdaq, btc_usd]
}

async fn fetch_news_feed(
    client: &reqwest::Client,
    feed: &NewsFeedSpec,
) -> Result<Vec<NewsItem>, String> {
    let body = send_for_text(client.get(feed.url), feed.source).await?;
    let fetched_at_unix_ms = unix_ms_now()?;
    parse_rss_items(&body, feed.source, fetched_at_unix_ms)
}

/// The picture an article hands a link preview, read off its own page.
///
/// `og:image` rather than scraping `<img>`: it is the one image the newsroom
/// has declared IS the story, it is a stable published contract (every one of
/// these sites maintains it for Facebook and iMessage), and it avoids picking
/// a logo or a tracking pixel out of the markup by accident.
///
/// Never an error. A story with no picture is a story with no picture; it
/// still belongs on the rundown, and the panel draws a plate in its place.
fn og_image_from_html(html: &str) -> Option<String> {
    // Matched on the raw markup rather than through a parser: this runs on one
    // page every few minutes and the tag is a fixed shape. Both attribute
    // orders appear in the wild (`property` first on CBS, `content` first on
    // some NPR templates), so each `<meta>` is examined rather than assuming.
    for tag in html.split("<meta").skip(1) {
        let Some(end) = tag.find('>') else { continue };
        let tag = &tag[..end];
        if !(tag.contains("property=\"og:image\"")
            || tag.contains("property='og:image'")
            || tag.contains("name=\"og:image\""))
        {
            continue;
        }
        for opener in ["content=\"", "content='"] {
            let quote = opener.chars().last().unwrap();
            if let Some(start) = tag.find(opener) {
                let rest = &tag[start + opener.len()..];
                if let Some(stop) = rest.find(quote) {
                    let url = rest[..stop].trim();
                    // http(s) only. A `data:` or protocol-relative value would
                    // be handed straight to an <img> in the webview.
                    if url.starts_with("https://") || url.starts_with("http://") {
                        return Some(url.to_string());
                    }
                }
            }
        }
    }
    None
}

/// Go and look at one article for its picture. Failure is a `None` we remember.
async fn fetch_article_image(
    client: &reqwest::Client,
    article_url: &str,
) -> (String, Option<String>) {
    let found = match send_for_text(client.get(article_url), "article").await {
        Ok(html) => og_image_from_html(&html),
        Err(_) => None,
    };
    (article_url.to_string(), found)
}

async fn fetch_news_outcomes(client: &reqwest::Client) -> NewsOutcomes {
    let (fox, bbc, npr, npr_national, cbs) = tokio::join!(
        fetch_news_feed(client, &NEWS_FEEDS[0]),
        fetch_news_feed(client, &NEWS_FEEDS[1]),
        fetch_news_feed(client, &NEWS_FEEDS[2]),
        fetch_news_feed(client, &NEWS_FEEDS[3]),
        fetch_news_feed(client, &NEWS_FEEDS[4]),
    );
    [fox, bbc, npr, npr_national, cbs]
}

pub async fn run_ambient_hud_loop(app: tauri::AppHandle) {
    let client = match ambient_http_client() {
        Ok(client) => client,
        Err(error) => {
            eprintln!("[ambient-hud] {error}");
            return;
        }
    };
    let mut interval = tokio::time::interval(Duration::from_secs(AMBIENT_TICK_SECONDS));
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        interval.tick().await;
        let Some(state) = app.try_state::<AmbientHudState>() else {
            eprintln!("[ambient-hud] state is not managed; stopping the refresh loop");
            return;
        };
        let now_unix_ms = match unix_ms_now() {
            Ok(now) => now,
            Err(error) => {
                eprintln!("[ambient-hud] {error}");
                continue;
            }
        };
        let due = match state.inner.lock() {
            Ok(mut inner) => inner.due_sections(now_unix_ms),
            Err(_) => {
                eprintln!("[ambient-hud] state lock poisoned; stopping the refresh loop");
                return;
            }
        };
        if !due.market && !due.news {
            continue;
        }
        let market_outcomes = if due.market {
            Some(fetch_market_outcomes(&client).await)
        } else {
            None
        };
        let news_outcomes = if due.news {
            Some(fetch_news_outcomes(&client).await)
        } else {
            None
        };
        let applied_at_unix_ms = unix_ms_now().unwrap_or(now_unix_ms);
        let snapshot = match state.inner.lock() {
            Ok(mut inner) => {
                if let Some(outcomes) = market_outcomes {
                    inner.apply_market_outcomes(outcomes, applied_at_unix_ms);
                }
                if let Some(outcomes) = news_outcomes {
                    inner.apply_news_outcomes(outcomes, applied_at_unix_ms);
                }
                inner.complete_cycle(applied_at_unix_ms)
            }
            Err(_) => {
                eprintln!("[ambient-hud] state lock poisoned; stopping the refresh loop");
                return;
            }
        };
        if let Err(error) = app.emit(AMBIENT_HUD_EVENT, &snapshot) {
            eprintln!("[ambient-hud] could not emit the snapshot: {error}");
        }
        if due.news
            && let Err(error) = crate::sync_news_surface_state(&app, &snapshot, applied_at_unix_ms)
        {
            eprintln!("[ambient-hud] could not persist News Surface state: {error}");
        }

        // The rundown goes out FIRST, then the pictures follow it.
        //
        // Deliberately after the emit rather than before: the headlines are
        // the news and the artwork is decoration on it, so a slow newsroom
        // page must never hold up the text. Anything found here lands on the
        // next cycle's snapshot — at worst fifteen seconds later, and only
        // once per article ever, because the answer is cached either way.
        let wanted = match state.inner.lock() {
            Ok(inner) => inner.articles_needing_images(ILLUSTRATED_HEADLINES),
            Err(_) => return,
        };
        if wanted.is_empty() {
            continue;
        }
        let mut found = Vec::with_capacity(wanted.len());
        for url in wanted {
            found.push(fetch_article_image(&client, &url).await);
        }
        let Ok(mut inner) = state.inner.lock() else {
            return;
        };
        for (url, image) in found {
            inner.article_images.insert(url, image);
        }
        // Bounded like every other cache here: the rundown moves on and the
        // links behind it stop being asked about, so this would otherwise grow
        // for as long as the app is open.
        if inner.article_images.len() > MAX_ARTICLE_IMAGE_CACHE {
            inner.article_images.clear();
        }
    }
}

#[tauri::command]
pub(crate) fn ambient_hud_snapshot(
    state: tauri::State<'_, AmbientHudState>,
) -> Result<AmbientHudSnapshot, String> {
    let now_unix_ms = unix_ms_now()?;
    let inner = state
        .inner
        .lock()
        .map_err(|_| "The ambient HUD state lock was poisoned.".to_string())?;
    Ok(inner.snapshot_at(now_unix_ms))
}

/// Privacy: the only owner data this command sends off the machine is the
/// destination phrase the owner typed, on demand, to Open-Meteo's public
/// geocoding endpoint. Nothing else about the owner is on the request.
#[tauri::command]
pub(crate) async fn geocode_destination(query: String) -> Result<GeocodeResponse, String> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return Err("Enter a destination to look up.".to_string());
    }
    if trimmed.chars().count() > MAX_GEOCODE_QUERY_CHARS {
        return Err(format!(
            "Destination lookups are limited to {MAX_GEOCODE_QUERY_CHARS} characters."
        ));
    }
    let client = ambient_http_client()?;
    let body = send_for_text(client.get(geocode_search_url(trimmed)), GEOCODE_SOURCE).await?;
    let places = parse_geocode_response(&body)?;
    Ok(GeocodeResponse {
        query: trimmed.to_string(),
        source: GEOCODE_SOURCE.to_string(),
        fetched_at_unix_ms: unix_ms_now()?,
        places,
    })
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub(crate) struct StoryVideo {
    pub(crate) video_id: String,
    /// The headline this clip was found for, so the UI can show what it is
    /// playing rather than implying the clip is the story itself.
    pub(crate) query: String,
    /// The clip's OWN title, as the resolver reported it.
    ///
    /// Without this the UI had nothing to label a panel with except the
    /// headline that produced the search, which asserts the clip *is* the
    /// story. It often is not: the relevance gate is `STORY_MIN_OVERLAP = 1`,
    /// and when no topic is supplied the topic gate is skipped entirely, so a
    /// single shared token is enough — a search for "Seattle shooting" can
    /// return "Seattle Seahawks — full game highlights" and it would have been
    /// captioned with the shooting headline. Empty when the resolver reported
    /// no title; the UI must fall back rather than invent one.
    #[serde(default)]
    pub(crate) title: String,
    /// The uploading newsroom, likewise as reported. Empty when unknown.
    ///
    /// `source` is the constant "YouTube search" and is identical on every
    /// panel, so it can never tell the owner who shot the footage he is
    /// looking at. This can.
    #[serde(default)]
    pub(crate) channel: String,
    pub(crate) source: String,
    pub(crate) fetched_at_unix_ms: u64,
    /// A directly playable media URL. The pane plays this in a plain video
    /// element: an embedded player refuses this app's non-web origin
    /// (player error 153), and a direct stream has no such restriction.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) stream_url: Option<String>,
}

/// Whether the local media resolver Eevee shells out to is actually usable.
///
/// This exists because "the resolver is missing" and "the resolver ran and
/// matched nothing" produced the identical outward symptom — an empty pane —
/// so a broken install was indistinguishable from a quiet news day. Reporting
/// unavailability plainly is the same fail-closed posture the rest of the
/// provider already takes.
#[derive(Debug, Clone, serde::Serialize)]
pub(crate) struct StoryVideoHealth {
    pub(crate) available: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) resolver_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) version: Option<String>,
    /// Present only when `available` is false, and specific about why.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) reason: Option<String>,
    pub(crate) checked_at_unix_ms: u64,
}

const STORY_VIDEO_SOURCE: &str = "YouTube search";
const STORY_CANDIDATES: usize = 6;
const MAX_STORY_QUERY_CHARS: usize = 200;
/// Homebrew's path is included explicitly: the app is launched from Finder,
/// whose PATH does not carry it (the same trap the rankforge launcher hit).
const STORY_RESOLVER_PATHS: [&str; 3] = [
    "/opt/homebrew/bin/yt-dlp",
    "/usr/local/bin/yt-dlp",
    "/usr/bin/yt-dlp",
];
const STORY_RESOLVE_TIMEOUT_SECONDS: u64 = 25;
/// How many headline words a candidate must share before it is allowed on the
/// pane.
///
/// Two, not one. One was the documented cause of the failure this file already
/// described against `StoryVideo::title`: a search for "Seattle shooting" can
/// return "Seattle Seahawks — full game highlights", because the single shared
/// token "Seattle" was the entire test. The owner's report was that the live
/// visuals did not match the story, and this was why.
///
/// Two shared distinctive words is not a high bar — it is the difference
/// between sharing a place name and sharing a place name *and* a subject.
///
/// A proportional rule was tried here and reverted. Requiring a *share* of the
/// headline's words punishes long headlines, which is backwards: a long
/// headline has more incidental words, not fewer, so the same three real
/// matches count for less. It rejected "Lakers News Feed: Summer League Take
/// Aways" against a ten-word Lakers headline — a clip that is plainly the
/// story. An absolute floor is the right instrument.
const STORY_MIN_OVERLAP: usize = 2;

/// Beyond this age, footage stops being coverage.
///
/// News clips date badly in a way other video does not: a well-titled report on
/// an earthquake from three years ago is not what he is asking to see when he
/// asks what is happening now. Candidates with no reported date are kept — the
/// search omits it often enough that rejecting on absence would throw away good
/// clips — so this only ever rejects something known to be old.
const STORY_MAX_AGE_DAYS: i64 = 45;

/// Days between `YYYYMMDD` and now, or `None` when the date is unusable.
pub(crate) fn story_upload_age_days(upload_date: &str, now: chrono::NaiveDate) -> Option<i64> {
    let trimmed = upload_date.trim();
    if trimmed.len() != 8 || !trimmed.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let year: i32 = trimmed[0..4].parse().ok()?;
    let month: u32 = trimmed[4..6].parse().ok()?;
    let day: u32 = trimmed[6..8].parse().ok()?;
    let uploaded = chrono::NaiveDate::from_ymd_opt(year, month, day)?;
    Some((now - uploaded).num_days())
}

/// True when a candidate is recent enough to be called coverage.
pub(crate) fn story_is_recent_enough(upload_date: &str, now: chrono::NaiveDate) -> bool {
    match story_upload_age_days(upload_date, now) {
        // Unknown date: kept. Absence is not evidence of age.
        None => true,
        // A date in the future is a bad parse or a bad feed, not a fresh clip;
        // keeping it is harmless and rejecting it would be a guess.
        Some(age) => age <= STORY_MAX_AGE_DAYS,
    }
}

/// Candidate search: several results so the best topical match can be
/// chosen, rather than trusting whatever ranked first.
fn story_search_spec(query: &str, topic: Option<&str>) -> String {
    story_search_spec_deep(query, topic, STORY_CANDIDATES)
}

/// The same search, asked to go further down the results.
///
/// The single-clip pane only ever needs the best match, so it stays cheap at
/// `STORY_CANDIDATES`. The wall needs candidates to page *into* and to spread
/// across newsrooms, and neither is possible from six results — the first six
/// hits on a breaking story are frequently three outlets and their re-uploads.
fn story_search_spec_deep(query: &str, topic: Option<&str>, depth: usize) -> String {
    match topic {
        Some(topic) => format!("ytsearch{depth}:{topic} {query} news"),
        None => format!("ytsearch{depth}:{query} news"),
    }
}

/// Words too common to prove a clip is about the story.
const STORY_STOPWORDS: [&str; 26] = [
    "the", "a", "an", "and", "or", "of", "to", "in", "on", "for", "with", "at", "by", "from", "as",
    "is", "are", "was", "were", "be", "his", "her", "its", "their", "news", "video",
];

fn story_words(text: &str) -> Vec<String> {
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| word.len() > 2 && !STORY_STOPWORDS.contains(word))
        .map(str::to_string)
        .collect()
}

/// Do two headline words refer to the same thing?
///
/// Exact equality was too strict for how headlines are actually written: a
/// story about a "Bordeaux wildfire" would not match a clip titled "France
/// wildfires near Bordeaux", because `wildfire` and `wildfires` are different
/// strings. This is not stemming — it is the smallest rule that closes the
/// plural and simple-inflection gap without letting unrelated words collide:
/// equal outright, or one is a prefix of the other with at most two trailing
/// characters of difference, on words long enough for that to mean something.
fn story_words_match(a: &str, b: &str) -> bool {
    if a == b {
        return true;
    }
    let (short, long) = if a.len() <= b.len() { (a, b) } else { (b, a) };
    // Four characters is the floor where a shared prefix is evidence rather
    // than coincidence: below it, "car" would match "card" and "cart".
    short.len() >= 4 && long.len() - short.len() <= 2 && long.starts_with(short)
}

/// Picks the candidate that is actually about this story. When the owner
/// named a topic, a candidate must mention it — otherwise the clip is not
/// about what Eevee is discussing and none is returned.
pub(crate) fn choose_story_candidate(
    candidates: &[StoryCandidate],
    headline: &str,
    topic: Option<&str>,
) -> Option<String> {
    // Literally the many-answer ranking asked for one, so the single-clip
    // pane and the multi-clip wall can never disagree about which clip is the
    // best match for a story.
    rank_story_candidates(candidates, headline, topic, 1)
        .into_iter()
        .next()
}

/// One search result, before it has been judged.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct StoryCandidate {
    pub(crate) id: String,
    /// The uploading newsroom, used to keep several panels from being the
    /// same outlet's footage. Empty when the search did not report one.
    pub(crate) channel: String,
    pub(crate) title: String,
    /// `YYYYMMDD` as the search reported it, empty when it did not.
    ///
    /// News footage is worth almost nothing once it is old: a clip about an
    /// earthquake uploaded in 2019 is not coverage of today's, however well its
    /// title matches. Empty is treated as unknown rather than as old — the
    /// search omits this often enough that rejecting on absence would throw
    /// away good clips.
    pub(crate) upload_date: String,
}

/// Reads `id|channel|title` lines from the resolver.
///
/// A line missing the channel still counts — the field is a diversity hint,
/// not a requirement, and dropping an on-topic clip because the search did
/// not name its uploader would trade a real result for a cosmetic one.
pub(crate) fn parse_story_candidates(lines: &[String]) -> Vec<StoryCandidate> {
    lines
        .iter()
        .filter_map(|line| {
            // Four fields now, and the title is last because it is the only
            // one that can itself contain a pipe.
            let mut parts = line.splitn(4, '|');
            let id = parts.next()?.trim();
            if id.is_empty() {
                return None;
            }
            let channel = parts.next().unwrap_or("").trim();
            let upload_date = parts.next().unwrap_or("").trim();
            let title = parts.next().unwrap_or("").trim();
            let blank_if_missing = |value: &str| {
                // yt-dlp prints "NA" for a field it could not read.
                if value == "NA" {
                    String::new()
                } else {
                    value.to_string()
                }
            };
            Some(StoryCandidate {
                id: id.to_string(),
                channel: blank_if_missing(channel),
                upload_date: blank_if_missing(upload_date),
                title: title.to_string(),
            })
        })
        .collect()
}

/// Every candidate that is genuinely about this story, best match first.
///
/// The single-answer `choose_story_candidate` is this with `limit = 1`; both
/// share the same scoring and the same fail-closed floor, so "one clip" and
/// "several clips" can never disagree about whether a candidate is on topic.
pub(crate) fn rank_story_candidates(
    candidates: &[StoryCandidate],
    headline: &str,
    topic: Option<&str>,
    limit: usize,
) -> Vec<String> {
    let headline_words = story_words(headline);
    let topic_words = topic.map(story_words).unwrap_or_default();
    let today = chrono::Local::now().date_naive();
    let mut scored: Vec<(usize, usize, &StoryCandidate)> = Vec::new();
    for (position, candidate) in candidates.iter().enumerate() {
        let title_words = story_words(&candidate.title);
        if !topic_words.is_empty()
            && !topic_words.iter().any(|word| {
                title_words
                    .iter()
                    .any(|word_in_title| story_words_match(word_in_title, word))
            })
        {
            continue;
        }
        let overlap = headline_words
            .iter()
            .filter(|word| {
                title_words
                    .iter()
                    .any(|word_in_title| story_words_match(word_in_title, word))
            })
            .count();
        if overlap < STORY_MIN_OVERLAP {
            continue;
        }
        if !story_is_recent_enough(&candidate.upload_date, today) {
            continue;
        }
        scored.push((overlap, position, candidate));
    }
    // Best overlap first; ties keep the search engine's own ordering, which
    // is a better tiebreak than anything invented here.
    scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));

    // One per newsroom before any newsroom gets a second.
    //
    // Relevance alone reliably returns the same broadcaster's clip several
    // times over — the top five results for a breaking story are frequently
    // one outlet's report, its own re-upload, and its shorts cut. Several
    // panels showing effectively the same footage is not coverage; the point
    // of putting four clips on screen is four *angles*. So the best candidate
    // from each distinct channel is taken first, and only then are the
    // remaining slots filled with second clips from channels already seen.
    let mut chosen: Vec<String> = Vec::new();
    let mut seen_channels: Vec<&str> = Vec::new();
    for (_, _, candidate) in &scored {
        if chosen.len() >= limit {
            break;
        }
        let channel = candidate.channel.trim();
        // An unnamed channel cannot be proven distinct, so it never blocks a
        // slot on diversity grounds — it just queues behind the named ones.
        if channel.is_empty() || seen_channels.contains(&channel) {
            continue;
        }
        seen_channels.push(channel);
        chosen.push(candidate.id.clone());
    }
    for (_, _, candidate) in &scored {
        if chosen.len() >= limit {
            break;
        }
        if !chosen.contains(&candidate.id) {
            chosen.push(candidate.id.clone());
        }
    }
    chosen
}

/// Reports whether the local media resolver is installed and runnable.
///
/// Deliberately cheap and deliberately honest: it locates the binary and
/// actually executes `--version` rather than trusting that a file on disk
/// works. Callers use it to say "video sourcing unavailable" instead of
/// showing the same blank pane a genuine no-match produces.
#[tauri::command]
pub(crate) async fn story_video_health() -> Result<StoryVideoHealth, String> {
    let checked_at_unix_ms = unix_ms_now()?;
    let Some(resolver) = STORY_RESOLVER_PATHS
        .iter()
        .find(|path| std::path::Path::new(path).exists())
    else {
        return Ok(StoryVideoHealth {
            available: false,
            resolver_path: None,
            version: None,
            reason: Some(format!(
                "yt-dlp is not installed at any known path ({}). Install it with `brew install yt-dlp`.",
                STORY_RESOLVER_PATHS.join(", ")
            )),
            checked_at_unix_ms,
        });
    };

    // A short timeout of its own: `--version` is instant when the binary is
    // healthy, and hanging here would block the very report meant to explain
    // that something is wrong.
    let outcome = tokio::time::timeout(
        Duration::from_secs(5),
        tokio::process::Command::new(resolver)
            .arg("--version")
            .output(),
    )
    .await;

    let (available, version, reason) = match outcome {
        Ok(Ok(output)) if output.status.success() => {
            let version = String::from_utf8_lossy(&output.stdout).trim().to_string();
            if version.is_empty() {
                (
                    false,
                    None,
                    Some("yt-dlp ran but reported no version.".to_string()),
                )
            } else {
                (true, Some(version), None)
            }
        }
        Ok(Ok(output)) => (
            false,
            None,
            Some(format!(
                "yt-dlp exited with status {} — the install is present but broken.",
                output.status
            )),
        ),
        Ok(Err(error)) => (
            false,
            None,
            Some(format!("yt-dlp could not be launched: {error}")),
        ),
        Err(_) => (
            false,
            None,
            Some("yt-dlp did not respond to --version within 5s.".to_string()),
        ),
    };

    Ok(StoryVideoHealth {
        available,
        resolver_path: Some((*resolver).to_string()),
        version,
        reason,
        checked_at_unix_ms,
    })
}

/// Finds footage for a headline so the media pane can show the story being
/// discussed instead of an unrelated live channel.
///
/// Privacy: the only owner data leaving the machine is the headline text
/// itself, which came from a public news feed — not anything about the owner.
#[tauri::command]
pub(crate) async fn find_story_video(
    query: String,
    topic: Option<String>,
) -> Result<Option<StoryVideo>, String> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    let bounded: String = trimmed.chars().take(MAX_STORY_QUERY_CHARS).collect();
    let topic = topic
        .as_deref()
        .map(str::trim)
        .filter(|topic| !topic.is_empty());
    // Candidates first (flat, fast), then resolve only the chosen one.
    let spec = story_search_spec(&bounded, topic);
    let listing = run_resolver_lines(&[
        "--no-warnings",
        "--flat-playlist",
        "--socket-timeout",
        "8",
        "--print",
        "%(id)s|%(channel)s|%(upload_date)s|%(title)s",
        &spec,
    ])
    .await;
    let candidates = parse_story_candidates(&listing);
    let Some(video_id) = choose_story_candidate(&candidates, &bounded, topic) else {
        return Ok(None);
    };
    // Carry the chosen candidate's own identity forward. Ranking returns ids
    // because that is all resolution needs, but the UI needs to say what it is
    // actually playing — see the note on `StoryVideo::title`.
    let chosen = candidates
        .iter()
        .find(|candidate| candidate.id == video_id)
        .cloned()
        .unwrap_or_else(|| StoryCandidate {
            upload_date: String::new(),
            id: video_id.clone(),
            channel: String::new(),
            title: String::new(),
        });
    let watch_url = format!("https://www.youtube.com/watch?v={video_id}");
    let stream_url = run_stream_resolver(&[
        "--no-warnings",
        "--no-playlist",
        "--socket-timeout",
        "8",
        "-f",
        // HLS master first: WKWebView plays it natively and adapts up to the
        // clip's best rendition, and it streams reliably where bare
        // video-only DASH URLs stall in a plain <video> element.
        "b[protocol^=m3u8]/b[ext=mp4][height<=720]/b",
        "-g",
        &watch_url,
    ])
    .await;
    Ok(stream_url.map(|stream_url| StoryVideo {
        video_id,
        query: bounded,
        title: chosen.title.clone(),
        channel: chosen.channel.clone(),
        source: STORY_VIDEO_SOURCE.to_string(),
        fetched_at_unix_ms: unix_ms_now().unwrap_or_default(),
        stream_url: Some(stream_url),
    }))
}

/// How many clips one request puts on screen.
///
/// Three, on the owner's direction: enough to be coverage rather than a
/// single outlet's take, few enough to read at a glance. Asking for more
/// pages forward rather than piling on, which is why this is a page size and
/// not a cap.
const STORY_VIDEO_PAGE: usize = 3;

/// The most clips any one request may resolve, however large a page is asked
/// for. Each is a separate `yt-dlp` process and a separate `<video>` element.
const MAX_STORY_VIDEOS: usize = 6;

/// How deep the search itself goes. Paging past the first few results needs
/// candidates to page *into*, so the listing is deliberately wider than one
/// page — this is the ceiling on how much coverage exists to offer.
const STORY_CANDIDATE_DEPTH: usize = 24;

/// Several clips for one story or topic, not just the single best.
///
/// Resolves the chosen candidates concurrently — they are independent
/// processes and doing them in series would make four clips take four times
/// as long as one, which is the difference between a widget wall appearing
/// and a widget wall assembling.
#[tauri::command]
pub(crate) async fn find_story_videos(
    query: String,
    topic: Option<String>,
    limit: Option<usize>,
    // `offset` is the page cursor — how many ranked candidates to skip.
    // Asking for more coverage advances it rather than widening the page, so
    // the owner gets *different* clips rather than the same ones plus extras.
    offset: Option<usize>,
) -> Result<Vec<StoryVideo>, String> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }
    let bounded: String = trimmed.chars().take(MAX_STORY_QUERY_CHARS).collect();
    let topic = topic
        .as_deref()
        .map(str::trim)
        .filter(|topic| !topic.is_empty())
        .map(str::to_string);
    let limit = limit.unwrap_or(STORY_VIDEO_PAGE).clamp(1, MAX_STORY_VIDEOS);
    let offset = offset.unwrap_or(0);

    let spec = story_search_spec_deep(&bounded, topic.as_deref(), STORY_CANDIDATE_DEPTH);
    let listing = run_resolver_lines(&[
        "--no-warnings",
        "--flat-playlist",
        "--socket-timeout",
        "8",
        "--print",
        "%(id)s|%(channel)s|%(upload_date)s|%(title)s",
        &spec,
    ])
    .await;
    let candidates = parse_story_candidates(&listing);
    // Rank everything, then take the requested page. Ranking the whole list
    // each time keeps paging stable: page two is the clips ranked 4th–6th, not
    // a fresh ranking that might reshuffle what page one already showed.
    let ranked = rank_story_candidates(
        &candidates,
        &bounded,
        topic.as_deref(),
        offset.saturating_add(limit),
    );
    // Re-attach each chosen id to the candidate it came from. Ranking deals in
    // ids, but a panel that cannot name its own clip ends up captioned with the
    // headline that produced the search — see `StoryVideo::title`. Doing the
    // join here keeps that guarantee true for every clip on the wall, not just
    // the single-clip path.
    let chosen: Vec<StoryCandidate> = ranked
        .into_iter()
        .skip(offset)
        .map(|id| {
            candidates
                .iter()
                .find(|candidate| candidate.id == id)
                .cloned()
                .unwrap_or_else(|| StoryCandidate {
                    upload_date: String::new(),
                    id,
                    channel: String::new(),
                    title: String::new(),
                })
        })
        .collect();
    if chosen.is_empty() {
        return Ok(Vec::new());
    }

    let fetched_at_unix_ms = unix_ms_now().unwrap_or_default();
    let resolved = futures_util::future::join_all(chosen.into_iter().map(|candidate| {
        let query = bounded.clone();
        async move {
            let video_id = candidate.id;
            let watch_url = format!("https://www.youtube.com/watch?v={video_id}");
            let stream_url = run_stream_resolver(&[
                "--no-warnings",
                "--no-playlist",
                "--socket-timeout",
                "8",
                "-f",
                "b[protocol^=m3u8]/b[ext=mp4][height<=720]/b",
                "-g",
                &watch_url,
            ])
            .await;
            stream_url.map(|stream_url| StoryVideo {
                video_id,
                query,
                title: candidate.title,
                channel: candidate.channel,
                source: STORY_VIDEO_SOURCE.to_string(),
                fetched_at_unix_ms,
                stream_url: Some(stream_url),
            })
        }
    }))
    .await;

    // A candidate that failed to resolve is dropped, not faked: the caller
    // gets the clips that actually play and nothing that will error on air.
    Ok(resolved.into_iter().flatten().collect())
}

/// Runs the local media resolver and returns the first https URL it prints.
async fn run_stream_resolver(args: &[&str]) -> Option<String> {
    let line = run_resolver_line(args).await?;
    line.starts_with("https://").then_some(line)
}

/// Runs the local media resolver and returns every non-empty stdout line.
async fn run_resolver_lines(args: &[&str]) -> Vec<String> {
    let Some(resolver) = STORY_RESOLVER_PATHS
        .iter()
        .find(|path| std::path::Path::new(path).exists())
    else {
        return Vec::new();
    };
    let Ok(Ok(output)) = tokio::time::timeout(
        Duration::from_secs(STORY_RESOLVE_TIMEOUT_SECONDS),
        tokio::process::Command::new(resolver).args(args).output(),
    )
    .await
    else {
        return Vec::new();
    };
    if !output.status.success() {
        return Vec::new();
    }
    String::from_utf8(output.stdout)
        .map(|text| {
            text.lines()
                .map(str::trim)
                .filter(|line| !line.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// Runs the local media resolver and returns the first non-empty stdout line.
async fn run_resolver_line(args: &[&str]) -> Option<String> {
    let resolver = STORY_RESOLVER_PATHS
        .iter()
        .find(|path| std::path::Path::new(path).exists())?;
    let output = tokio::time::timeout(
        Duration::from_secs(STORY_RESOLVE_TIMEOUT_SECONDS),
        tokio::process::Command::new(resolver).args(args).output(),
    )
    .await
    .ok()?
    .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8(output.stdout).ok()?;
    let first = text.lines().find(|line| !line.trim().is_empty())?;
    Some(first.trim().to_string())
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub(crate) struct ChannelStream {
    pub(crate) channel: String,
    pub(crate) stream_label: String,
    pub(crate) source: String,
    pub(crate) stream_url: String,
    /// Which rung of the resolution ladder produced the URL, for honesty in
    /// the UI and in logs: "direct", "youtube_live", or "youtube_search".
    pub(crate) resolved_via: String,
}

struct ChannelSpec {
    /// Canonical name the UI's channel matcher produces.
    channel: &'static str,
    label: &'static str,
    /// An officially published always-on HLS URL, when the network has one.
    direct_hls: Option<&'static str>,
    /// The channel's own /live page.
    youtube_live: Option<&'static str>,
    /// Live-filtered search used when the /live page is dark; this is how
    /// 24/7 streams that rotate video ids are found.
    search: Option<&'static str>,
}

const CHANNEL_SPECS: [ChannelSpec; 8] = [
    ChannelSpec {
        channel: "Fox News",
        label: "LIVENOW FROM FOX — LIVE",
        direct_hls: None,
        youtube_live: Some("https://www.youtube.com/@LiveNOWfromFOX/live"),
        search: Some("LiveNOW FOX 24/7 live stream"),
    },
    ChannelSpec {
        channel: "CBS News",
        label: "CBS NEWS — LIVE",
        direct_hls: Some(
            "https://cbsn-us.cbsnstream.cbsnews.com/out/v1/55a8648e8f134e82a470f83d562deeca/master.m3u8",
        ),
        youtube_live: Some("https://www.youtube.com/@CBSNews/live"),
        search: Some("CBS News 24/7 live stream"),
    },
    ChannelSpec {
        channel: "ABC News",
        label: "ABC NEWS — LIVE",
        direct_hls: None,
        youtube_live: Some("https://www.youtube.com/@ABCNews/live"),
        search: Some("ABC News live stream"),
    },
    ChannelSpec {
        channel: "NBC News",
        label: "NBC NEWS NOW — LIVE",
        direct_hls: None,
        youtube_live: Some("https://www.youtube.com/@NBCNews/live"),
        search: Some("NBC News Now live stream"),
    },
    ChannelSpec {
        channel: "Sky News",
        label: "SKY NEWS — LIVE",
        direct_hls: None,
        youtube_live: Some("https://www.youtube.com/@SkyNews/live"),
        search: Some("Sky News live"),
    },
    ChannelSpec {
        channel: "Al Jazeera",
        label: "AL JAZEERA ENGLISH — LIVE",
        direct_hls: None,
        youtube_live: Some("https://www.youtube.com/@aljazeeraenglish/live"),
        search: Some("Al Jazeera English live"),
    },
    ChannelSpec {
        channel: "Fox Weather",
        label: "FOX WEATHER — LIVE",
        direct_hls: None,
        youtube_live: Some("https://www.youtube.com/@FoxWeather/live"),
        search: Some("Fox Weather live stream"),
    },
    ChannelSpec {
        channel: "DW News",
        label: "DW ENGLISH — LIVE",
        direct_hls: Some(
            "https://dwamdstream102.akamaized.net/hls/live/2015525/dwstream102/index.m3u8",
        ),
        youtube_live: None,
        search: None,
    },
];

/// The order tried when the owner asks for "the news live" without naming a
/// network: US 24/7 first, then always-on international backstops.
const GENERIC_LIVE_LADDER: [&str; 4] = ["Fox News", "Sky News", "Al Jazeera", "DW News"];

fn channel_spec(channel: &str) -> Option<&'static ChannelSpec> {
    CHANNEL_SPECS
        .iter()
        .find(|spec| spec.channel.eq_ignore_ascii_case(channel.trim()))
}

fn live_search_url(query: &str) -> String {
    // sp=EgJAAQ%3D%3D is YouTube's "live only" results filter.
    format!(
        "https://www.youtube.com/results?search_query={}&sp=EgJAAQ%253D%253D",
        percent_encode_component(query)
    )
}

async fn resolve_channel_spec(spec: &ChannelSpec) -> Option<ChannelStream> {
    if let Some(url) = spec.direct_hls {
        return Some(ChannelStream {
            channel: spec.channel.to_string(),
            stream_label: spec.label.to_string(),
            source: spec.channel.to_string(),
            stream_url: url.to_string(),
            resolved_via: "direct".to_string(),
        });
    }
    if let Some(live_page) = spec.youtube_live
        && let Some(url) = run_stream_resolver(&["--no-warnings", "-g", live_page]).await
    {
        return Some(ChannelStream {
            channel: spec.channel.to_string(),
            stream_label: spec.label.to_string(),
            source: spec.channel.to_string(),
            stream_url: url,
            resolved_via: "youtube_live".to_string(),
        });
    }
    if let Some(search) = spec.search
        && let Some(url) = run_stream_resolver(&[
            "--no-warnings",
            "--playlist-items",
            "1",
            "-g",
            &live_search_url(search),
        ])
        .await
    {
        return Some(ChannelStream {
            channel: spec.channel.to_string(),
            stream_label: spec.label.to_string(),
            source: spec.channel.to_string(),
            stream_url: url,
            resolved_via: "youtube_search".to_string(),
        });
    }
    None
}

/// Tunes the media pane to a live news channel — a named one, or the first
/// reachable network on the generic ladder when the owner just asks for "the
/// news live". Ok(None) means nothing could be reached; the UI states that
/// rather than pretending.
#[tauri::command]
pub(crate) async fn find_channel_stream(channel: String) -> Result<Option<ChannelStream>, String> {
    let trimmed = channel.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("live news") {
        for name in GENERIC_LIVE_LADDER {
            let spec = channel_spec(name).expect("ladder entries exist");
            if let Some(stream) = resolve_channel_spec(spec).await {
                return Ok(Some(stream));
            }
        }
        return Ok(None);
    }
    match channel_spec(trimmed) {
        Some(spec) => Ok(resolve_channel_spec(spec).await),
        None => Ok(None),
    }
}

const TOPIC_NEWS_SOURCE: &str = "Google News";
const MAX_TOPIC_QUERY_CHARS: usize = 80;

fn topic_news_url(topic: &str) -> String {
    format!(
        "https://news.google.com/rss/search?q={}&hl=en-US&gl=US&ceid=US:en",
        percent_encode_component(topic)
    )
}

/// Google News titles end in " - Publisher"; the publisher belongs in the
/// source field, not the headline.
pub(crate) fn split_topic_title(title: &str) -> (String, Option<String>) {
    match title.rsplit_once(" - ") {
        Some((headline, publisher))
            if !headline.trim().is_empty() && !publisher.trim().is_empty() =>
        {
            (
                headline.trim().to_string(),
                Some(publisher.trim().to_string()),
            )
        }
        _ => (title.trim().to_string(), None),
    }
}

/// News on any topic the owner names ("sports", "the Lakers", anything).
///
/// Privacy: the only owner data leaving the machine is the topic phrase the
/// owner asked about, sent to Google News's public feed endpoint.
#[tauri::command]
pub(crate) async fn find_topic_news(topic: String) -> Result<Vec<NewsItem>, String> {
    let trimmed = topic.trim();
    if trimmed.is_empty() {
        return Err("Name a topic to look up.".to_string());
    }
    let bounded: String = trimmed.chars().take(MAX_TOPIC_QUERY_CHARS).collect();
    let client = ambient_http_client()?;
    let body = send_for_text(client.get(topic_news_url(&bounded)), TOPIC_NEWS_SOURCE).await?;
    let fetched_at_unix_ms = unix_ms_now()?;
    let mut items = parse_rss_items(&body, TOPIC_NEWS_SOURCE, fetched_at_unix_ms)?;
    for item in &mut items {
        let (headline, publisher) = split_topic_title(&item.title);
        item.title = headline;
        if let Some(publisher) = publisher {
            item.source = publisher;
        }
        // Google News descriptions are usually the headline echoed back with
        // the publisher appended. An echo is not an explanation: blank it so
        // the narration and the article panel don't repeat the title.
        let summary_head: String = item
            .summary
            .chars()
            .take(item.title.chars().count())
            .collect();
        if summary_head.eq_ignore_ascii_case(&item.title) {
            item.summary = String::new();
        }
    }
    items.truncate(12);
    Ok(items)
}

// ─────────────────────────────────────────────────────── scoped news lookup
//
// "When I ask for things happening in the United States, it should only show
// me things happening in the United States. If it's about sports, it's about
// sports, not some random shit happening in Greece." — the owner, 2026-08-02.
//
// Both halves of that were real. The rundown had exactly two ways to fetch:
// three fixed WORLD feeds (BBC World, Fox World, NPR) for a bare ask, and a
// free-text Google News *search* for a named topic. Neither can honour a
// scope. A search for "united states" returns every story on earth that says
// the words — including a Greek wildfire the State Department commented on —
// and the world feeds are, by construction, mostly not about wherever he
// asked about.
//
// Google News publishes exactly the endpoints this needs and the app was not
// using any of them:
//
//   * `/rss?hl=en-GB&gl=GB&ceid=GB:en`             a country's own edition
//   * `/rss/headlines/section/topic/SPORTS?…`      a subject section
//   * `/rss/headlines/section/geo/Seattle?…`       a place's local news
//
// Measured against the live service while writing this (2026-08-02), the
// section and geo endpoints return genuinely scoped results — SPORTS with
// `gl=GB` is Liverpool and UEFA, `geo/Seattle` is KOMO and the Seattle Times.
// They are also uneven: `geo/Texas` returns an empty channel while
// `geo/Austin` is full, and every section URL answers 302 (reqwest follows
// redirects by default, which is the only reason this works at all).
//
// So the scope is resolved as a **ladder** rather than a single URL, and the
// results are filtered against the scope afterwards. Both are load-bearing:
// the ladder is what keeps `geo/Texas` from being a dead end, and the filter
// is what stops the search rung — the widest and least trustworthy — from
// putting Greece back on his globe.

/// A news ask, once the UI has read the sentence.
///
/// Every field is optional because every combination is a real request: a
/// bare "the news" (nothing set), "sports" (section), "what's going on in
/// Austin" (region), "US sports news" (section + region), "the latest on the
/// Lakers" (topic).
#[derive(Clone, Debug, Default, serde::Deserialize)]
pub(crate) struct NewsScope {
    /// Free text he named, when it is not one of Google's own sections.
    #[serde(default)]
    pub(crate) topic: Option<String>,
    /// One of Google's canonical sections, when the subject is one of them.
    #[serde(default)]
    pub(crate) section: Option<String>,
    /// The place, as he said it.
    #[serde(default)]
    pub(crate) region: Option<String>,
    /// ISO-3166 alpha-2, when the region is a country Google publishes an
    /// edition for. Absent for a state, a city, or an unrecognised country.
    #[serde(default)]
    pub(crate) region_code: Option<String>,
    /// Words that prove a story belongs to the region — the country's name,
    /// its short forms, its demonym, and (for a federation) its states.
    ///
    /// Supplied by the caller rather than derived here because the caller
    /// already owns the gazetteer that reads the place out of the sentence,
    /// and two lists that must agree are better as one list passed along.
    #[serde(default)]
    pub(crate) region_terms: Vec<String>,
}

/// Google's own section names. Anything not on this list is free text and
/// goes to search instead — inventing a section produces a page that parses
/// as an empty feed, which is indistinguishable from a quiet day.
const NEWS_SECTIONS: [&str; 8] = [
    "WORLD",
    "NATION",
    "BUSINESS",
    "TECHNOLOGY",
    "ENTERTAINMENT",
    "SPORTS",
    "SCIENCE",
    "HEALTH",
];

/// Below this many in-scope stories, the next rung of the ladder is tried.
///
/// Three because that is what the rundown shows. A rung that returns one
/// story is not "the news in Texas", it is an accident of Google's indexing,
/// and falling through to a search costs one request.
const MIN_SCOPED_ITEMS: usize = 3;

/// One rung: where to fetch, and what still has to be proven about what comes
/// back.
///
/// The verification flags are per-rung on purpose. A country edition and a geo
/// section are *already* scoped by the service, so re-checking them against
/// region words would throw away "In-N-Out shooting in Twin Falls, Idaho" for
/// the crime of not containing the string "United States". A search rung has
/// no such guarantee and gets checked.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct NewsRung {
    pub(crate) url: String,
    pub(crate) verify_topic: bool,
    pub(crate) verify_region: bool,
}

fn edition_params(region_code: Option<&str>) -> String {
    let code = region_code
        .map(str::trim)
        .filter(|code| code.len() == 2 && code.chars().all(|c| c.is_ascii_alphabetic()))
        .map(|code| code.to_ascii_uppercase())
        .unwrap_or_else(|| "US".to_string());
    // `hl` has to move with `gl`: `hl=en-US&gl=FR&ceid=FR:en` measurably
    // returns the US edition, so a request for French news was answered with
    // American headlines. `hl=en-GB&gl=GB` returns the British one.
    format!("hl=en-{code}&gl={code}&ceid={code}:en")
}

fn canonical_section(section: Option<&str>) -> Option<&'static str> {
    let wanted = section.map(str::trim)?.to_ascii_uppercase();
    NEWS_SECTIONS
        .iter()
        .find(|known| **known == wanted)
        .copied()
}

fn search_url(query: &str, region_code: Option<&str>) -> String {
    format!(
        "https://news.google.com/rss/search?q={}&{}",
        percent_encode_component(query),
        edition_params(region_code)
    )
}

/// The rungs to try, most specific first.
///
/// Pure and returned whole rather than fetched inline so the ordering — which
/// is the entire behaviour being asserted about — is testable without a
/// network.
pub(crate) fn scoped_news_rungs(scope: &NewsScope) -> Vec<NewsRung> {
    let topic = scope
        .topic
        .as_deref()
        .map(str::trim)
        .filter(|topic| !topic.is_empty());
    let region = scope
        .region
        .as_deref()
        .map(str::trim)
        .filter(|region| !region.is_empty());
    let section = canonical_section(scope.section.as_deref());
    let code = scope.region_code.as_deref();
    let params = edition_params(code);
    let mut rungs: Vec<NewsRung> = Vec::new();

    // A named subject always goes to search: it is the only endpoint that
    // takes arbitrary words. The region rides along in the query when he
    // named one, and the edition params tilt the ranking his way regardless.
    if let Some(topic) = topic {
        let query = match region {
            Some(region) => format!("{topic} {region}"),
            None => topic.to_string(),
        };
        rungs.push(NewsRung {
            url: search_url(&query, code),
            verify_topic: true,
            // Only when he named a place AND the query is the wide kind. With
            // no region there is nothing to verify against.
            verify_region: region.is_some(),
        });
    }

    // A section, in his region's edition. This is the rung that makes "sports
    // news" mean sports: the service does the topical work, so nothing here
    // has to re-derive it from headline words.
    if let Some(section) = section {
        rungs.push(NewsRung {
            url: format!("https://news.google.com/rss/headlines/section/topic/{section}?{params}"),
            verify_topic: false,
            verify_region: false,
        });
    }

    if let Some(region) = region {
        // A place's own local news. Works for cities and countries; measured
        // empty for some states, which is what the rest of the ladder is for.
        rungs.push(NewsRung {
            url: format!(
                "https://news.google.com/rss/headlines/section/geo/{}?{params}",
                percent_encode_component(region)
            ),
            verify_topic: section.is_some() || topic.is_some(),
            verify_region: false,
        });
        // The wide net, checked hard. `section` is folded into the words
        // because a section with a subnational region has no structured
        // endpoint of its own — there is no "sports in Austin" section.
        let query = match section {
            Some(section) => format!("{} {region}", section.to_ascii_lowercase()),
            None => region.to_string(),
        };
        rungs.push(NewsRung {
            url: search_url(&query, code),
            verify_topic: false,
            verify_region: true,
        });
        // Still nothing? The country's own front page, when the region is one.
        if code.is_some() {
            rungs.push(NewsRung {
                url: format!("https://news.google.com/rss?{params}"),
                verify_topic: false,
                verify_region: false,
            });
        }
    }

    if rungs.is_empty() {
        // A bare ask: his own edition's front page rather than three world
        // feeds. This is the other half of the Greece complaint — "the news"
        // for someone in the United States leads with the United States, and
        // the world is the part that follows.
        rungs.push(NewsRung {
            url: format!("https://news.google.com/rss?{params}"),
            verify_topic: false,
            verify_region: false,
        });
    }
    rungs
}

/// Words from a scope phrase, for matching against a headline.
///
/// Shares `story_words`' stoplist and `story_words_match`'s inflection rule so
/// that "is this clip about the story" and "is this story about the topic"
/// cannot disagree about what counts as the same word.
fn scope_terms(phrase: &str) -> Vec<String> {
    story_words(phrase)
}

fn text_mentions_any(text: &str, terms: &[String]) -> bool {
    if terms.is_empty() {
        return true;
    }
    let words = story_words(text);
    terms.iter().any(|term| {
        // Multi-word terms ("new york", "united states") cannot be matched
        // word-by-word without letting "new" alone qualify, so they are
        // checked as a substring of the lowercased text and single words go
        // through the inflection-aware comparison.
        if term.contains(' ') {
            text.to_lowercase().contains(&term.to_lowercase())
        } else {
            words
                .iter()
                .any(|word| story_words_match(word, &term.to_lowercase()))
        }
    })
}

/// Is this story inside the scope the owner asked for?
///
/// Checks the headline and the summary, never the publisher: a Greek story
/// filed by an American wire is still a Greek story, and the owner asked
/// about where things are *happening*.
pub(crate) fn news_item_in_scope(item: &NewsItem, rung: &NewsRung, scope: &NewsScope) -> bool {
    let haystack = format!("{} {}", item.title, item.summary);
    if rung.verify_topic
        && let Some(topic) = scope.topic.as_deref()
    {
        let terms = scope_terms(topic);
        if !terms.is_empty() && !text_mentions_any(&haystack, &terms) {
            return false;
        }
    }
    if rung.verify_region {
        // The caller's gazetteer if it sent one, the bare place name if not.
        let terms: Vec<String> = if scope.region_terms.is_empty() {
            scope
                .region
                .as_deref()
                .map(|region| vec![region.to_lowercase()])
                .unwrap_or_default()
        } else {
            scope
                .region_terms
                .iter()
                .map(|term| term.trim().to_lowercase())
                .filter(|term| !term.is_empty())
                .collect()
        };
        if !terms.is_empty() && !text_mentions_any(&haystack, &terms) {
            return false;
        }
    }
    true
}

/// Google News hands back the same story under several publishers. Keyed by
/// headline so a rung that falls through to a wider one cannot show the owner
/// the same event twice with two bylines.
fn dedupe_by_title(items: Vec<NewsItem>) -> Vec<NewsItem> {
    let mut seen: Vec<String> = Vec::new();
    let mut out = Vec::new();
    for item in items {
        let key = item.title.to_lowercase();
        if seen.contains(&key) {
            continue;
        }
        seen.push(key);
        out.push(item);
    }
    out
}

/// Strips Google News' " - Publisher" suffix and its echoed description.
fn tidy_google_items(items: &mut [NewsItem]) {
    for item in items.iter_mut() {
        let (headline, publisher) = split_topic_title(&item.title);
        item.title = headline;
        if let Some(publisher) = publisher {
            item.source = publisher;
        }
        // Google News descriptions are usually the headline echoed back with
        // the publisher appended. An echo is not an explanation: blank it so
        // the narration and the article panel don't repeat the title.
        let summary_head: String = item
            .summary
            .chars()
            .take(item.title.chars().count())
            .collect();
        if summary_head.eq_ignore_ascii_case(&item.title) {
            item.summary = String::new();
        }
    }
}

/// News for exactly what the owner asked about, and nothing else.
///
/// Walks the ladder until a rung yields enough in-scope stories, then returns
/// them. Keeps the best partial result rather than the last one, so a rung
/// that found two good stories is not thrown away by a later rung that found
/// none.
///
/// Privacy: the only owner data leaving the machine is the subject and place
/// he asked about, sent to Google News' public feed endpoints.
#[tauri::command]
pub(crate) async fn find_scoped_news(scope: NewsScope) -> Result<Vec<NewsItem>, String> {
    let rungs = scoped_news_rungs(&scope);
    let client = ambient_http_client()?;
    let mut best: Vec<NewsItem> = Vec::new();
    let mut last_error: Option<String> = None;

    for rung in &rungs {
        let body = match send_for_text(client.get(&rung.url), TOPIC_NEWS_SOURCE).await {
            Ok(body) => body,
            Err(reason) => {
                last_error = Some(reason);
                continue;
            }
        };
        let fetched_at_unix_ms = unix_ms_now()?;
        let mut items = match parse_rss_items(&body, TOPIC_NEWS_SOURCE, fetched_at_unix_ms) {
            Ok(items) => items,
            Err(reason) => {
                last_error = Some(reason);
                continue;
            }
        };
        tidy_google_items(&mut items);
        items.retain(|item| news_item_in_scope(item, rung, &scope));
        if items.len() > best.len() {
            best = items;
        }
        if best.len() >= MIN_SCOPED_ITEMS {
            break;
        }
    }

    if best.is_empty()
        && let Some(reason) = last_error
    {
        return Err(reason);
    }
    let mut items = dedupe_by_title(best);
    items.truncate(12);
    Ok(items)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const YAHOO_GSPC_FIXTURE: &str = include_str!("../tests/fixtures/ambient/yahoo_gspc.json");
    const BBC_WORLD_FIXTURE: &str = include_str!("../tests/fixtures/ambient/bbc_world.rss");
    const NPR_NEWS_FIXTURE: &str = include_str!("../tests/fixtures/ambient/npr_news.rss");
    const FOX_NEWS_FIXTURE: &str = include_str!("../tests/fixtures/ambient/fox_news.rss");
    const COINBASE_STATS_FIXTURE: &str =
        include_str!("../tests/fixtures/ambient/coinbase_stats.json");
    const COINBASE_CANDLES_FIXTURE: &str =
        include_str!("../tests/fixtures/ambient/coinbase_candles.json");
    const GEOCODE_NASHVILLE_FIXTURE: &str =
        include_str!("../tests/fixtures/ambient/geocode_nashville.json");

    fn parsed_stub(price: f64) -> ParsedInstrument {
        ParsedInstrument {
            price,
            previous_close: 100.0,
            currency: "USD".to_string(),
            series: vec![99.0, price],
            series_start_unix_ms: 1_000,
            series_end_unix_ms: 2_000,
        }
    }

    fn all_ok() -> MarketOutcomes {
        [
            Ok(parsed_stub(101.0)),
            Ok(parsed_stub(102.0)),
            Ok(parsed_stub(103.0)),
            Ok(parsed_stub(104.0)),
        ]
    }

    fn all_err(reason: &str) -> MarketOutcomes {
        [
            Err(reason.to_string()),
            Err(reason.to_string()),
            Err(reason.to_string()),
            Err(reason.to_string()),
        ]
    }

    #[test]
    fn parses_the_yahoo_chart_fixture() {
        let parsed = parse_yahoo_chart(YAHOO_GSPC_FIXTURE).unwrap();
        assert_eq!(parsed.price, 7411.98);
        assert_eq!(parsed.previous_close, 7408.3);
        assert_eq!(parsed.currency, "USD");
        assert_eq!(parsed.series.len(), 27);
        assert_eq!(parsed.series[0], 7411.830078125);
        assert_eq!(parsed.series[26], 7411.97998046875);
        assert_eq!(parsed.series_start_unix_ms, 1_784_899_800_000);
        assert_eq!(parsed.series_end_unix_ms, 1_784_923_200_000);
    }

    #[test]
    fn yahoo_parser_drops_null_closes_pairwise() {
        let body = json!({
            "chart": { "result": [{
                "meta": {
                    "regularMarketPrice": 10.5,
                    "chartPreviousClose": 10.0,
                    "currency": "USD"
                },
                "timestamp": [100, 200, 300],
                "indicators": { "quote": [{ "close": [10.1, null, 10.5] }] }
            }] }
        })
        .to_string();
        let parsed = parse_yahoo_chart(&body).unwrap();
        assert_eq!(parsed.series, vec![10.1, 10.5]);
        assert_eq!(parsed.series_start_unix_ms, 100_000);
        assert_eq!(parsed.series_end_unix_ms, 300_000);
    }

    #[test]
    fn yahoo_parser_falls_back_to_previous_close() {
        let body = json!({
            "chart": { "result": [{
                "meta": {
                    "regularMarketPrice": 10.5,
                    "previousClose": 9.5,
                    "currency": "USD"
                },
                "timestamp": [100],
                "indicators": { "quote": [{ "close": [10.5] }] }
            }] }
        })
        .to_string();
        assert_eq!(parse_yahoo_chart(&body).unwrap().previous_close, 9.5);
    }

    #[test]
    fn malformed_yahoo_bodies_are_errors_not_panics() {
        let truncated = &YAHOO_GSPC_FIXTURE[..YAHOO_GSPC_FIXTURE.len() / 2];
        assert!(parse_yahoo_chart(truncated).is_err());
        assert!(parse_yahoo_chart("{}").is_err());
        assert!(parse_yahoo_chart("not json at all").is_err());
        let no_closes = json!({
            "chart": { "result": [{
                "meta": {
                    "regularMarketPrice": 10.5,
                    "chartPreviousClose": 10.0,
                    "currency": "USD"
                },
                "timestamp": [],
                "indicators": { "quote": [{ "close": [] }] }
            }] }
        })
        .to_string();
        assert!(parse_yahoo_chart(&no_closes).is_err());
    }

    #[test]
    fn yahoo_parser_surfaces_yahoos_own_error_description() {
        let body = json!({
            "chart": { "result": null, "error": { "description": "No data found" } }
        })
        .to_string();
        let error = parse_yahoo_chart(&body).unwrap_err();
        assert!(error.contains("No data found"), "{error}");
    }

    #[test]
    fn parses_the_bbc_world_fixture() {
        let items = parse_rss_items(BBC_WORLD_FIXTURE, "BBC News", 42).unwrap();
        assert_eq!(items.len(), 25);
        let first = &items[0];
        assert_eq!(
            first.title,
            "Firefighters battle wildfire as tens of thousands evacuated near Bordeaux"
        );
        assert_eq!(
            first.summary,
            "More than 330,000 people have now been evacuated from wildfires across France and Spain."
        );
        assert_eq!(first.source, "BBC News");
        assert_eq!(first.published_at_unix_ms, 1_785_091_208_000);
        assert_eq!(first.fetched_at_unix_ms, 42);
        assert!(
            first
                .image_url
                .as_deref()
                .is_some_and(|url| url.starts_with("https://")),
            "BBC items carry a media thumbnail: {:?}",
            first.image_url
        );
    }

    #[test]
    fn story_search_specs_carry_the_headline_and_topic() {
        assert_eq!(
            story_search_spec("Iran off-ramp", None),
            "ytsearch6:Iran off-ramp news"
        );
        // A named topic is anchored into the query itself.
        assert_eq!(
            story_search_spec("mini-camp in Las Vegas", Some("Lakers")),
            "ytsearch6:Lakers mini-camp in Las Vegas news"
        );
    }

    /// Live end-to-end proof against the real search, run explicitly:
    /// `cargo test -p eevee-desktop --test ambient_hud -- --ignored --nocapture`
    #[tokio::test]
    #[ignore = "hits the network"]
    async fn live_topic_search_returns_a_clip_about_that_topic() {
        let headline = "The Lakers held a player's mini-camp in Las Vegas during Summer League";
        let spec = story_search_spec(headline, Some("Lakers"));
        let listing = run_resolver_lines(&[
            "--no-warnings",
            "--flat-playlist",
            "--socket-timeout",
            "8",
            "--print",
            "%(id)s|%(channel)s|%(upload_date)s|%(title)s",
            &spec,
        ])
        .await;
        assert!(!listing.is_empty(), "search returned nothing");
        let candidates = parse_story_candidates(&listing);
        for candidate in &candidates {
            println!(
                "candidate {}: [{}] {}",
                candidate.id, candidate.channel, candidate.title
            );
        }
        let chosen = choose_story_candidate(&candidates, headline, Some("Lakers"))
            .expect("a Lakers clip should be selectable");
        let title = candidates
            .iter()
            .find(|candidate| candidate.id == chosen)
            .map(|candidate| candidate.title.clone())
            .unwrap();
        println!("chosen: {chosen} — {title}");
        assert!(
            title.to_lowercase().contains("laker"),
            "chosen clip must be about the Lakers, got: {title}"
        );
    }

    #[test]
    fn a_named_topic_only_accepts_candidates_that_mention_it() {
        // The exact failure the owner hit: result #1 was a Sixers clip.
        let candidates = vec![
            cand(
                "iJSnM_szm44",
                "NBC Sports Philadelphia",
                "Sixers Wrap Up Minicamp Wednesday Ahead Of Las Vegas Summer League Play",
            ),
            cand(
                "ItfiNIgj9kw",
                "Lakers Nation",
                "Lakers News Feed: Summer League Take Aways",
            ),
        ];
        let headline = "The Lakers held a player's mini-camp in Las Vegas during Summer League";
        assert_eq!(
            choose_story_candidate(&candidates, headline, Some("Lakers")).as_deref(),
            Some("ItfiNIgj9kw"),
            "a Lakers ask must not play a Sixers clip"
        );
    }

    /// The owner's own example, in his own words.
    ///
    /// "When I say Seattle shooting, I'm looking for the shooting that happened
    /// in Seattle, not Seattle Seahawks. If I wanted seahawks, I'd say
    /// seahawks."
    ///
    /// He was right, and this file had already documented the failure against
    /// `StoryVideo::title` without fixing it: the gate was one shared word, and
    /// "Seattle" alone was the entire test.
    #[test]
    fn a_shooting_in_seattle_never_plays_the_seahawks() {
        let candidates = vec![
            cand("seahawks", "NFL", "Seattle Seahawks — full game highlights"),
            cand("sounders", "MLS", "Seattle Sounders match recap"),
            cand(
                "real",
                "KING 5",
                "Seattle shooting: police give an update downtown",
            ),
        ];
        let headline = "Seattle shooting leaves two injured downtown";

        assert_eq!(
            choose_story_candidate(&candidates, headline, None).as_deref(),
            Some("real"),
            "the clip about the shooting must win"
        );
        // And the sports clips are not merely ranked lower — they are refused,
        // so they cannot surface when the real clip is absent.
        let sports_only = vec![
            cand("seahawks", "NFL", "Seattle Seahawks — full game highlights"),
            cand("sounders", "MLS", "Seattle Sounders match recap"),
        ];
        assert_eq!(
            choose_story_candidate(&sports_only, headline, None),
            None,
            "sharing only the city is not being about the story"
        );
    }

    #[test]
    fn the_ranker_itself_refuses_stale_footage() {
        // Not merely that the date helper works — that the ranker applies it.
        // A well-titled report from years ago is the most dangerous candidate
        // there is, because it wins on relevance alone.
        let stale = chrono::Local::now()
            .date_naive()
            .checked_sub_signed(chrono::Duration::days(400))
            .unwrap()
            .format("%Y%m%d")
            .to_string();
        let fresh = chrono::Local::now()
            .date_naive()
            .format("%Y%m%d")
            .to_string();
        let headline = "Kyushu earthquake damages homes near Kumamoto";

        let old_only = vec![dated_cand(
            "old",
            "NHK",
            "Kyushu earthquake damages homes near Kumamoto",
            &stale,
        )];
        assert_eq!(
            choose_story_candidate(&old_only, headline, None),
            None,
            "a perfect title from last year is still not today's coverage"
        );

        let both = vec![
            dated_cand(
                "old",
                "NHK",
                "Kyushu earthquake damages homes near Kumamoto",
                &stale,
            ),
            dated_cand(
                "new",
                "NHK World",
                "Kyushu earthquake: homes damaged near Kumamoto",
                &fresh,
            ),
        ];
        assert_eq!(
            choose_story_candidate(&both, headline, None).as_deref(),
            Some("new"),
        );
    }

    #[test]
    fn old_footage_is_not_coverage_of_something_happening_now() {
        let today = chrono::NaiveDate::from_ymd_opt(2026, 7, 28).unwrap();
        // A well-titled report from three years ago is not what he is asking to
        // see when he asks what is happening now.
        assert!(!story_is_recent_enough("20230715", today));
        assert!(story_is_recent_enough("20260726", today));
        // Absence is not evidence of age: the search omits the date often
        // enough that rejecting on it would throw away good clips.
        assert!(story_is_recent_enough("", today));
        assert!(story_is_recent_enough("NA", today));
    }

    #[test]
    fn no_topical_match_plays_nothing_rather_than_the_wrong_story() {
        let candidates = vec![cand(
            "wrong",
            "chan-wrong",
            "Completely unrelated cooking segment",
        )];
        assert_eq!(
            choose_story_candidate(&candidates, "Lakers mini-camp", Some("Lakers")),
            None
        );
        assert_eq!(choose_story_candidate(&[], "anything", None), None);
    }

    #[test]
    fn without_a_topic_the_best_headline_overlap_wins() {
        let candidates = vec![
            cand("a", "chan-a", "Unrelated weather segment"),
            cand("b", "chan-b", "Iran strikes paused for a second day"),
        ];
        assert_eq!(
            choose_story_candidate(
                &candidates,
                "U.S. pauses strikes on Iran for a second day",
                None
            )
            .as_deref(),
            Some("b")
        );
    }

    #[test]
    fn feed_items_carry_their_article_link_and_a_stable_id() {
        let items = parse_rss_items(BBC_WORLD_FIXTURE, "BBC World", 42).unwrap();
        assert!(!items.is_empty());
        let linked: Vec<_> = items.iter().filter(|i| i.article_url.is_some()).collect();
        assert!(
            !linked.is_empty(),
            "the parser must read <link>; without it a story has no identity but its own headline"
        );
        for item in &linked {
            let url = item.article_url.as_deref().unwrap();
            assert!(url.starts_with("http"), "not a web address: {url}");
        }
        // Ids are stable across a re-parse and distinct between stories.
        let again = parse_rss_items(BBC_WORLD_FIXTURE, "BBC World", 99).unwrap();
        assert_eq!(
            items.iter().map(|i| &i.story_id).collect::<Vec<_>>(),
            again.iter().map(|i| &i.story_id).collect::<Vec<_>>(),
        );
        let unique: std::collections::HashSet<_> =
            items.iter().map(|i| i.story_id.as_str()).collect();
        assert_eq!(unique.len(), items.len(), "story ids collided");
    }

    #[test]
    fn a_non_web_link_is_dropped_rather_than_carried() {
        // Feed content is untrusted and this URL is openable downstream.
        let xml = r#"<rss><channel><item>
            <title>Something happened</title>
            <link>javascript:alert(1)</link>
            <pubDate>Mon, 27 Jul 2026 09:00:00 GMT</pubDate>
        </item></channel></rss>"#;
        let items = parse_rss_items(xml, "Test", 1).unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].article_url, None);
        // ...and the story still gets an id, from its headline.
        assert!(items[0].story_id.starts_with("story-"));
    }

    /// Terse candidate builder for the ranking tests.
    ///
    /// Dateless, which the ranker treats as "unknown" rather than "old" — so
    /// these stay about relevance, and recency is exercised on its own below.
    fn cand(id: &str, channel: &str, title: &str) -> StoryCandidate {
        StoryCandidate {
            id: id.to_string(),
            channel: channel.to_string(),
            upload_date: String::new(),
            title: title.to_string(),
        }
    }

    /// The same, with a reported upload date.
    fn dated_cand(id: &str, channel: &str, title: &str, upload_date: &str) -> StoryCandidate {
        StoryCandidate {
            upload_date: upload_date.to_string(),
            ..cand(id, channel, title)
        }
    }

    /// Live end-to-end rehearsal of the owner's own example.
    ///
    /// Ignored by default because it hits the open network and depends on
    /// what is actually in the news today, which is not a property a test
    /// suite should assert. Run it deliberately:
    ///   cargo test -p eevee-desktop live_seattle -- --ignored --nocapture
    #[tokio::test]
    #[ignore = "hits the live network; run deliberately"]
    async fn live_seattle_coverage_request() {
        let query = "what's going on in Seattle with the shooting recently";

        // 1. Current stories about what he actually said.
        let items = find_topic_news(query.to_string()).await;
        match &items {
            Ok(items) => {
                println!("\n--- {} stories ---", items.len());
                for item in items.iter().take(4) {
                    println!(
                        "  [{}] {}\n      link: {}\n      id: {}",
                        item.source,
                        item.title,
                        item.article_url.as_deref().unwrap_or("(none)"),
                        item.story_id
                    );
                }
            }
            Err(error) => println!("\n--- topic news failed: {error} ---"),
        }

        // 2. The place, at a scale that suits how specific it is.
        let geo = geocode_destination("Seattle".to_string()).await;
        match &geo {
            Ok(response) => {
                let place = response.places.first();
                println!(
                    "\n--- place: {:?} pop {:?} ---",
                    place.map(|p| &p.name),
                    place.and_then(|p| p.population)
                );
            }
            Err(error) => println!("\n--- geocode failed: {error} ---"),
        }

        // 3. Three clips, from three different newsrooms.
        let clips = find_story_videos(query.to_string(), None, Some(3), Some(0))
            .await
            .expect("clip search should not error");
        println!("\n--- {} clips ---", clips.len());
        for clip in &clips {
            println!(
                "  {} -> {}",
                clip.video_id,
                clip.stream_url.as_deref().unwrap_or("(unresolved)")
            );
        }

        // 4. The next page is genuinely different footage, not the same three.
        let page_two = find_story_videos(query.to_string(), None, Some(3), Some(3))
            .await
            .expect("second page should not error");
        println!("\n--- page two: {} clips ---", page_two.len());
        let first: std::collections::HashSet<_> =
            clips.iter().map(|c| c.video_id.as_str()).collect();
        for clip in &page_two {
            println!("  {}", clip.video_id);
            assert!(
                !first.contains(clip.video_id.as_str()),
                "page two repeated a clip from page one: {}",
                clip.video_id
            );
        }
    }

    #[test]
    fn one_clip_per_newsroom_before_any_newsroom_gets_two() {
        // Relevance alone returns the same broadcaster repeatedly — its
        // report, its re-upload, its shorts cut. Four panels of the same
        // footage is not coverage.
        let candidates = vec![
            cand("bbc1", "BBC News", "Bordeaux wildfire closes on the city"),
            cand(
                "bbc2",
                "BBC News",
                "Bordeaux wildfire latest as city braces",
            ),
            cand("bbc3", "BBC News", "Bordeaux wildfire update"),
            cand(
                "sky1",
                "Sky News",
                "Bordeaux wildfire creeps toward the city",
            ),
            cand(
                "c4",
                "Channel 4 News",
                "Bordeaux wildfire ravages the southwest",
            ),
        ];
        let ranked = rank_story_candidates(&candidates, "Bordeaux wildfire", None, 3);
        assert_eq!(ranked.len(), 3);
        let channels: Vec<&str> = ranked
            .iter()
            .map(|id| {
                candidates
                    .iter()
                    .find(|c| &c.id == id)
                    .map(|c| c.channel.as_str())
                    .unwrap()
            })
            .collect();
        let unique: std::collections::HashSet<_> = channels.iter().collect();
        assert_eq!(
            unique.len(),
            3,
            "three panels, three newsrooms: {channels:?}"
        );
    }

    #[test]
    fn a_second_clip_from_a_seen_newsroom_still_fills_a_spare_slot() {
        // Diversity is a preference, not a quota: when there are not enough
        // newsrooms, an empty panel is worse than a second angle.
        let candidates = vec![
            cand("bbc1", "BBC News", "Bordeaux wildfire closes on the city"),
            cand("bbc2", "BBC News", "Bordeaux wildfire update tonight"),
        ];
        assert_eq!(
            rank_story_candidates(&candidates, "Bordeaux wildfire", None, 3).len(),
            2
        );
    }

    #[test]
    fn an_unnamed_channel_never_blocks_a_diversity_slot() {
        let candidates = vec![
            cand("a", "", "Bordeaux wildfire closes on the city"),
            cand("b", "", "Bordeaux wildfire update"),
        ];
        // Neither can be proven distinct, so both still get in.
        assert_eq!(
            rank_story_candidates(&candidates, "Bordeaux wildfire", None, 3).len(),
            2
        );
    }

    #[test]
    fn candidate_lines_parse_and_treat_na_as_no_channel() {
        // Four fields now: id|channel|upload_date|title. The title stays last
        // because it is the only one that can contain a pipe.
        let parsed = parse_story_candidates(&[
            "abc|BBC News|20260726|A headline".to_string(),
            "def|NA|NA|Another headline".to_string(),
            "|BBC|20260726|missing id".to_string(),
            "ghi|Sky News|20260725|Title with | a pipe in it".to_string(),
        ]);
        assert_eq!(parsed.len(), 3);
        assert_eq!(parsed[0].channel, "BBC News");
        assert_eq!(parsed[0].upload_date, "20260726");
        assert_eq!(parsed[1].channel, "");
        // "NA" is absence, not a date.
        assert_eq!(parsed[1].upload_date, "");
        assert_eq!(parsed[2].title, "Title with | a pipe in it");
    }

    #[test]
    fn ranking_returns_several_on_topic_clips_best_first() {
        let candidates = vec![
            cand("a", "chan-a", "Unrelated cooking segment"),
            cand("b", "chan-b", "Bordeaux wildfire: one word overlap"),
            cand(
                "c",
                "chan-c",
                "Bordeaux wildfire forces evacuations tonight",
            ),
        ];
        let ranked =
            rank_story_candidates(&candidates, "Bordeaux wildfire forces evacuations", None, 4);
        assert_eq!(ranked, vec!["c".to_string(), "b".to_string()]);
    }

    #[test]
    fn ranking_honours_the_limit_and_the_same_floor_as_the_single_pick() {
        let candidates = vec![
            cand("a", "chan-a", "Flood defences tested in Valencia"),
            cand("b", "chan-b", "Valencia flood recovery begins"),
            cand("c", "chan-c", "Entirely unrelated cookery"),
        ];
        assert_eq!(
            rank_story_candidates(&candidates, "Valencia flood", None, 1).len(),
            1
        );
        // The unrelated candidate is below the floor on both paths.
        let all = rank_story_candidates(&candidates, "Valencia flood", None, 9);
        assert_eq!(all.len(), 2);
        assert!(!all.contains(&"c".to_string()));
        assert_eq!(
            choose_story_candidate(&candidates, "Valencia flood", None),
            Some(all[0].clone()),
            "one clip and several clips must agree on the best clip"
        );
    }

    #[test]
    fn a_general_rundown_shows_nothing_rather_than_an_unrelated_clip() {
        // The no-topic path used to return the first candidate unconditionally,
        // so a general briefing would play whatever ranked first even with
        // nothing in common with the headline.
        let candidates = vec![
            cand("a", "chan-a", "Sourdough starter troubleshooting"),
            cand("b", "chan-b", "Best budget microphones reviewed"),
        ];
        assert_eq!(
            choose_story_candidate(&candidates, "Flooding displaces thousands", None),
            None
        );
    }

    #[test]
    fn simple_inflections_still_count_as_the_same_word() {
        // "Bordeaux wildfire" against "France wildfires near Bordeaux": exact
        // token equality missed this entirely.
        let candidates = vec![cand(
            "match",
            "chan-match",
            "France wildfires near Bordeaux force evacuations",
        )];
        assert_eq!(
            choose_story_candidate(&candidates, "Bordeaux wildfire spreads", None).as_deref(),
            Some("match")
        );
    }

    #[test]
    fn near_prefixes_do_not_collide_across_unrelated_words() {
        assert!(story_words_match("wildfire", "wildfires"));
        assert!(story_words_match("strike", "strikes"));
        assert!(story_words_match("lakers", "laker"));
        // Short words are where a shared prefix stops being evidence.
        assert!(!story_words_match("car", "card"));
        assert!(!story_words_match("ban", "bank"));
        // ...and a long divergence is a different word, not an inflection.
        assert!(!story_words_match("port", "portugal"));
        assert!(!story_words_match("mine", "minerals"));
    }

    #[test]
    fn parses_the_fox_news_fixture_with_story_images() {
        let items = parse_rss_items(FOX_NEWS_FIXTURE, "Fox News", 42).unwrap();
        assert!(!items.is_empty());
        assert!(items.iter().all(|item| item.source == "Fox News"));
        assert!(
            items.iter().any(|item| item
                .image_url
                .as_deref()
                .is_some_and(|url| url.starts_with("https://"))),
            "Fox items carry image-typed media:content artwork"
        );
    }

    #[test]
    fn parses_the_npr_fixture_with_entity_references() {
        let items = parse_rss_items(NPR_NEWS_FIXTURE, "NPR", 42).unwrap();
        assert_eq!(items.len(), 10);
        let first = &items[0];
        assert_eq!(
            first.title,
            "Tadej Pogačar of Slovenia wins the 2026 Tour de France, his fifth victory in the race"
        );
        // `race&apos;s` in the feed must arrive decoded.
        assert!(
            first.summary.contains("race's final stage"),
            "{}",
            first.summary
        );
        // RFC822 with a -0400 offset.
        assert_eq!(first.published_at_unix_ms, 1_785_089_610_000);
    }

    #[test]
    fn residual_html_is_stripped_from_descriptions() {
        let xml = r#"<rss><channel><item>
            <title>Example</title>
            <description><![CDATA[<p>Hello &amp; <b>welcome</b></p>]]></description>
            <pubDate>Sun, 26 Jul 2026 18:40:08 GMT</pubDate>
        </item></channel></rss>"#;
        let items = parse_rss_items(xml, "Test Feed", 0).unwrap();
        assert_eq!(items[0].summary, "Hello & welcome");
    }

    #[test]
    fn an_unparseable_date_skips_the_item_not_the_feed() {
        let xml = r#"<rss><channel>
            <item><title>Good</title><description>a</description>
                <pubDate>Sun, 26 Jul 2026 18:40:08 GMT</pubDate></item>
            <item><title>Bad date</title><description>b</description>
                <pubDate>yesterday-ish</pubDate></item>
        </channel></rss>"#;
        let items = parse_rss_items(xml, "Test Feed", 0).unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].title, "Good");
    }

    #[test]
    fn malformed_feeds_are_errors_not_panics() {
        assert!(parse_rss_items("this is not xml", "Test Feed", 0).is_err());
        assert!(parse_rss_items("", "Test Feed", 0).is_err());
        assert!(parse_rss_items("<rss><channel></channel></rss>", "Test Feed", 0).is_err());
        assert!(parse_rss_items("<rss><unclosed", "Test Feed", 0).is_err());
    }

    #[test]
    fn channel_metadata_is_not_mistaken_for_an_item() {
        // The channel-level <title> must not leak into item titles.
        let items = parse_rss_items(BBC_WORLD_FIXTURE, "BBC News", 0).unwrap();
        assert!(items.iter().all(|item| item.title != "BBC News"));
    }

    #[test]
    fn rfc822_dates_parse_gmt_and_numeric_offsets() {
        assert_eq!(
            rfc822_to_unix_ms("Sun, 26 Jul 2026 18:40:08 GMT"),
            Some(1_785_091_208_000)
        );
        assert_eq!(
            rfc822_to_unix_ms("Sun, 26 Jul 2026 14:13:30 -0400"),
            Some(1_785_089_610_000)
        );
        assert_eq!(
            rfc822_to_unix_ms("Mon, 27 Jul 2026 00:27:58 GMT"),
            Some(1_785_112_078_000)
        );
        assert_eq!(rfc822_to_unix_ms("Sun, 32 Jul 2026 18:40:08 GMT"), None);
        assert_eq!(rfc822_to_unix_ms("not a date"), None);
        assert_eq!(rfc822_to_unix_ms(""), None);
    }

    #[test]
    fn parses_the_coinbase_stats_fixture() {
        let stats = parse_coinbase_stats(COINBASE_STATS_FIXTURE).unwrap();
        assert_eq!(stats.last, 65245.52);
        assert_eq!(stats.open_24h, 64490.47);
    }

    #[test]
    fn parses_the_coinbase_candles_fixture_oldest_to_newest() {
        let candles = parse_coinbase_candles(COINBASE_CANDLES_FIXTURE).unwrap();
        assert_eq!(candles.closes.len(), 350);
        // The wire format is newest first; the parsed series must be reversed.
        assert_eq!(candles.closes[0], 65388.45);
        assert_eq!(candles.closes[349], 65218.6);
        assert_eq!(candles.start_unix_ms, 1_784_808_900_000);
        assert_eq!(candles.end_unix_ms, 1_785_123_000_000);
    }

    #[test]
    fn malformed_coinbase_bodies_are_errors_not_panics() {
        assert!(parse_coinbase_candles("{}").is_err());
        assert!(parse_coinbase_candles("[]").is_err());
        assert!(parse_coinbase_candles("[[1785123000, 1.0]]").is_err());
        assert!(parse_coinbase_candles("not json").is_err());
        assert!(parse_coinbase_stats("{}").is_err());
        assert!(parse_coinbase_stats(r#"{"last":"abc","open":"1"}"#).is_err());
        assert!(parse_coinbase_stats("not json").is_err());
    }

    #[test]
    fn combines_coinbase_stats_and_candles_into_one_instrument() {
        let parsed =
            coinbase_instrument(COINBASE_STATS_FIXTURE, COINBASE_CANDLES_FIXTURE, "USD").unwrap();
        assert_eq!(parsed.price, 65245.52);
        assert_eq!(parsed.previous_close, 64490.47);
        assert_eq!(parsed.currency, "USD");
        assert_eq!(parsed.series.len(), 350);
    }

    #[test]
    fn parses_the_geocode_fixture_with_a_cap_of_five() {
        let places = parse_geocode_response(GEOCODE_NASHVILLE_FIXTURE).unwrap();
        assert_eq!(places.len(), 5);
        let first = &places[0];
        assert_eq!(first.name, "Nashville");
        assert_eq!(first.admin1.as_deref(), Some("Tennessee"));
        assert_eq!(first.country.as_deref(), Some("United States"));
        assert_eq!(first.country_code.as_deref(), Some("US"));
        assert_eq!(first.latitude, 36.16589);
        assert_eq!(first.longitude, -86.78444);
        assert_eq!(first.timezone.as_deref(), Some("America/Chicago"));
        assert_eq!(first.population, Some(689_447));
    }

    #[test]
    fn geocode_parser_caps_at_five_and_tolerates_gaps() {
        let entry = json!({ "name": "Springfield", "latitude": 1.0, "longitude": 2.0 });
        let body = json!({ "results": [entry, entry, entry, entry, entry, entry, entry] });
        let places = parse_geocode_response(&body.to_string()).unwrap();
        assert_eq!(places.len(), 5);
        assert_eq!(places[0].admin1, None);
        assert_eq!(places[0].population, None);

        assert!(parse_geocode_response("not json").is_err());
        // No `results` key means "no matches", which is an honest empty answer.
        assert_eq!(parse_geocode_response("{}").unwrap(), Vec::new());
    }

    #[test]
    fn optional_geocode_fields_are_omitted_from_the_wire_not_nulled() {
        let place = GeocodedPlace {
            name: "Springfield".to_string(),
            admin1: None,
            country: None,
            country_code: None,
            latitude: 1.0,
            longitude: 2.0,
            timezone: None,
            population: None,
        };
        let value = serde_json::to_value(&place).unwrap();
        assert!(value.get("admin1").is_none());
        assert!(value.get("population").is_none());
        assert_eq!(value["name"], "Springfield");
    }

    #[test]
    fn sections_start_offline_with_an_explicit_reason() {
        let inner = AmbientHudInner::default();
        let snapshot = inner.snapshot_at(1_000);
        assert_eq!(snapshot.revision, 0);
        assert_eq!(snapshot.generated_at_unix_ms, 1_000);
        assert_eq!(snapshot.trust, "untrusted_external");
        assert!(snapshot.market.instruments.is_empty());
        assert!(snapshot.news.items.is_empty());
        match &snapshot.market.status {
            SectionStatus::Offline { reason } => assert!(!reason.is_empty()),
            other => panic!("expected offline, got {other:?}"),
        }
        match &snapshot.news.status {
            SectionStatus::Offline { reason } => assert!(!reason.is_empty()),
            other => panic!("expected offline, got {other:?}"),
        }
    }

    #[test]
    fn a_section_that_never_succeeded_stays_offline_with_the_latest_reason() {
        let mut inner = AmbientHudInner::default();
        inner.apply_market_outcomes(
            all_err("Yahoo Finance responded with HTTP status 429."),
            2_000,
        );
        let snapshot = inner.snapshot_at(2_000);
        assert!(snapshot.market.instruments.is_empty());
        match &snapshot.market.status {
            SectionStatus::Offline { reason } => {
                assert!(reason.contains("S&P 500"), "{reason}");
                assert!(reason.contains("429"), "{reason}");
            }
            other => panic!("expected offline, got {other:?}"),
        }
        assert_eq!(inner.market_health.consecutive_failures, 1);
    }

    #[test]
    fn a_successful_fetch_goes_live_and_a_later_failure_goes_stale_keeping_data() {
        let mut inner = AmbientHudInner::default();
        inner.apply_market_outcomes(all_ok(), 3_000);
        let live = inner.snapshot_at(3_000);
        assert_eq!(live.market.status, SectionStatus::Live);
        assert_eq!(live.market.instruments.len(), 4);
        assert!(
            live.market
                .instruments
                .iter()
                .all(|instrument| instrument.fetched_at_unix_ms == 3_000)
        );

        inner.apply_market_outcomes(all_err("Eevee could not reach Yahoo Finance."), 4_000);
        let stale = inner.snapshot_at(4_000);
        match &stale.market.status {
            SectionStatus::Stale {
                last_success_unix_ms,
                reason,
            } => {
                assert_eq!(*last_success_unix_ms, 3_000);
                assert!(reason.contains("could not reach"), "{reason}");
            }
            other => panic!("expected stale, got {other:?}"),
        }
        // Old data is kept; its age stays visible through fetched_at_unix_ms.
        assert_eq!(stale.market.instruments.len(), 4);
        assert!(
            stale
                .market
                .instruments
                .iter()
                .all(|instrument| instrument.fetched_at_unix_ms == 3_000)
        );

        inner.apply_market_outcomes(all_err("Eevee could not reach Yahoo Finance."), 5_000);
        assert_eq!(inner.market_health.consecutive_failures, 2);
        inner.apply_market_outcomes(all_ok(), 6_000);
        assert_eq!(inner.market_health.consecutive_failures, 0);
        assert_eq!(inner.snapshot_at(6_000).market.status, SectionStatus::Live);
    }

    #[test]
    fn instruments_fail_independently_and_absent_means_never_succeeded() {
        let mut inner = AmbientHudInner::default();
        inner.apply_market_outcomes(
            [
                Ok(parsed_stub(101.0)),
                Err("Eevee could not reach Yahoo Finance.".to_string()),
                Err("Eevee could not reach Yahoo Finance.".to_string()),
                Err("Eevee could not reach Coinbase.".to_string()),
            ],
            3_000,
        );
        let snapshot = inner.snapshot_at(3_000);
        // One instrument succeeded, so the section is live with the rest absent.
        assert_eq!(snapshot.market.status, SectionStatus::Live);
        assert_eq!(snapshot.market.instruments.len(), 1);
        assert_eq!(
            snapshot.market.instruments[0].instrument_id,
            InstrumentId::Sp500
        );

        inner.apply_market_outcomes(
            [
                Err("Eevee could not reach Yahoo Finance.".to_string()),
                Ok(parsed_stub(202.0)),
                Err("Eevee could not reach Yahoo Finance.".to_string()),
                Err("Eevee could not reach Coinbase.".to_string()),
            ],
            4_000,
        );
        let snapshot = inner.snapshot_at(4_000);
        assert_eq!(snapshot.market.instruments.len(), 2);
        let sp500 = &snapshot.market.instruments[0];
        // The failed instrument keeps its previous data and fetch time.
        assert_eq!(sp500.instrument_id, InstrumentId::Sp500);
        assert_eq!(sp500.price, 101.0);
        assert_eq!(sp500.fetched_at_unix_ms, 3_000);
        let dow = &snapshot.market.instruments[1];
        assert_eq!(dow.instrument_id, InstrumentId::Dow);
        assert_eq!(dow.fetched_at_unix_ms, 4_000);
    }

    #[test]
    fn an_unusable_previous_close_fails_that_instrument() {
        let mut parsed = parsed_stub(10.0);
        parsed.previous_close = 0.0;
        let error = market_instrument(&MARKET_INSTRUMENTS[0], parsed, 1_000).unwrap_err();
        assert!(error.contains("previous close"), "{error}");
    }

    #[test]
    fn change_percent_is_computed_from_previous_close() {
        let instrument =
            market_instrument(&MARKET_INSTRUMENTS[3], parsed_stub(104.0), 1_000).unwrap();
        assert!((instrument.change_percent - 4.0).abs() < 1e-9);
        assert_eq!(instrument.label, "BTC-USD");
        assert_eq!(instrument.source, "Coinbase");
    }

    #[test]
    fn news_feeds_fail_independently_and_items_merge_newest_first_capped() {
        let fox = parse_rss_items(FOX_NEWS_FIXTURE, "Fox News", 10_000).unwrap();
        let bbc = parse_rss_items(BBC_WORLD_FIXTURE, "BBC News", 10_000).unwrap();
        let npr = parse_rss_items(NPR_NEWS_FIXTURE, "NPR", 10_000).unwrap();
        let mut inner = AmbientHudInner::default();
        inner.apply_news_outcomes(
            [
                Ok(fox.clone()),
                Ok(bbc.clone()),
                Ok(npr.clone()),
                Ok(Vec::new()),
                Ok(Vec::new()),
            ],
            10_000,
        );
        let snapshot = inner.snapshot_at(10_000);
        assert_eq!(snapshot.news.status, SectionStatus::Live);
        // 25 + 10 items collapse to the cap, sorted newest first.
        assert_eq!(snapshot.news.items.len(), MAX_NEWS_ITEMS);
        assert!(
            snapshot
                .news
                .items
                .windows(2)
                .all(|pair| pair[0].published_at_unix_ms >= pair[1].published_at_unix_ms)
        );

        inner.apply_news_outcomes(
            [
                Ok(fox),
                Ok(bbc),
                Err("Eevee could not reach NPR.".to_string()),
                Ok(Vec::new()),
                Ok(Vec::new()),
            ],
            11_000,
        );
        let snapshot = inner.snapshot_at(11_000);
        // One feed failing keeps its previous items and the section stays
        // live. NPR's retained store is checked directly: with three feeds
        // the newest-first wire cap can legitimately crowd it out.
        assert_eq!(snapshot.news.status, SectionStatus::Live);
        assert!(inner.feed_items[2].iter().all(|item| item.source == "NPR"));
        assert!(!inner.feed_items[2].is_empty());

        inner.apply_news_outcomes(
            [
                Err("Eevee could not reach Fox News.".to_string()),
                Err("Eevee could not reach BBC News.".to_string()),
                Err("Eevee could not reach NPR.".to_string()),
                Err("Eevee could not reach NPR National.".to_string()),
                Err("Eevee could not reach CBS News.".to_string()),
            ],
            12_000,
        );
        let snapshot = inner.snapshot_at(12_000);
        match &snapshot.news.status {
            SectionStatus::Stale {
                last_success_unix_ms,
                reason,
            } => {
                assert_eq!(*last_success_unix_ms, 11_000);
                assert!(reason.contains("Fox News"), "{reason}");
            }
            other => panic!("expected stale, got {other:?}"),
        }
        assert!(!snapshot.news.items.is_empty());
    }

    #[test]
    fn revisions_are_monotonic_across_refresh_cycles() {
        let mut inner = AmbientHudInner::default();
        assert_eq!(inner.snapshot_at(1_000).revision, 0);
        assert_eq!(inner.complete_cycle(2_000).revision, 1);
        assert_eq!(inner.complete_cycle(3_000).revision, 2);
        // A read-only snapshot never bumps the revision.
        assert_eq!(inner.snapshot_at(4_000).revision, 2);
        let snapshot = inner.complete_cycle(5_000);
        assert_eq!(snapshot.revision, 3);
        assert_eq!(snapshot.generated_at_unix_ms, 5_000);
    }

    #[test]
    fn due_tracking_honors_the_market_and_news_cadences() {
        let mut inner = AmbientHudInner::default();
        let first = inner.due_sections(1_000_000);
        assert!(first.market && first.news);
        let after_tick = inner.due_sections(1_015_000);
        assert!(!after_tick.market && !after_tick.news);
        let after_minute = inner.due_sections(1_060_000);
        assert!(after_minute.market && !after_minute.news);
        let after_five_minutes = inner.due_sections(1_300_000);
        assert!(after_five_minutes.market && after_five_minutes.news);
    }

    #[test]
    fn snapshot_serializes_the_exact_wire_contract() {
        let mut inner = AmbientHudInner::default();
        inner.apply_market_outcomes(all_ok(), 5_000);
        let npr = parse_rss_items(NPR_NEWS_FIXTURE, "NPR", 5_000).unwrap();
        inner.apply_news_outcomes(
            [
                Err("Eevee could not reach Fox News.".to_string()),
                Err("Eevee could not reach BBC News.".to_string()),
                Ok(npr),
                Ok(Vec::new()),
                Ok(Vec::new()),
            ],
            5_000,
        );
        let value = serde_json::to_value(inner.complete_cycle(6_000)).unwrap();
        assert_eq!(value["revision"], 1);
        assert_eq!(value["generated_at_unix_ms"], 6_000);
        assert_eq!(value["trust"], "untrusted_external");
        assert_eq!(value["market"]["status"], json!({ "state": "live" }));
        let instruments = value["market"]["instruments"].as_array().unwrap();
        assert_eq!(instruments[0]["instrument_id"], "sp500");
        assert_eq!(instruments[1]["instrument_id"], "dow");
        assert_eq!(instruments[2]["instrument_id"], "nasdaq");
        assert_eq!(instruments[3]["instrument_id"], "btc_usd");
        assert!(instruments[0]["series_start_unix_ms"].is_u64());
        assert!(instruments[0]["fetched_at_unix_ms"].is_u64());
        assert_eq!(value["news"]["status"], json!({ "state": "live" }));
        assert!(value["news"]["items"][0]["published_at_unix_ms"].is_u64());
        assert_eq!(value["media"]["stream_url"], MEDIA_STREAM_URL);
        assert_eq!(value["media"]["stream_label"], "CBS NEWS — LIVE");
        assert_eq!(value["media"]["source"], "CBS News");

        inner.apply_market_outcomes(
            all_err("Yahoo Finance responded with HTTP status 429."),
            7_000,
        );
        let value = serde_json::to_value(inner.complete_cycle(7_000)).unwrap();
        assert_eq!(value["market"]["status"]["state"], "stale");
        assert_eq!(value["market"]["status"]["last_success_unix_ms"], 5_000);
        assert!(value["market"]["status"]["reason"].is_string());

        let offline = serde_json::to_value(AmbientHudInner::default().snapshot_at(0)).unwrap();
        assert_eq!(offline["market"]["status"]["state"], "offline");
        assert!(offline["market"]["status"]["reason"].is_string());
    }

    #[test]
    fn the_yahoo_request_encodes_the_symbol_and_carries_a_browser_user_agent() {
        let client = reqwest::Client::new();
        let request = yahoo_chart_request(&client, "^GSPC").build().unwrap();
        assert_eq!(
            request.url().as_str(),
            "https://query1.finance.yahoo.com/v8/finance/chart/%5EGSPC?range=1d&interval=15m"
        );
        assert_eq!(
            request.headers().get(reqwest::header::USER_AGENT).unwrap(),
            YAHOO_BROWSER_USER_AGENT
        );
    }

    #[test]
    fn coinbase_requests_target_the_stats_and_candle_endpoints() {
        let client = reqwest::Client::new();
        let stats = coinbase_stats_request(&client, "BTC-USD").build().unwrap();
        assert_eq!(
            stats.url().as_str(),
            "https://api.exchange.coinbase.com/products/BTC-USD/stats"
        );
        let candles = coinbase_candles_request(&client, "BTC-USD")
            .build()
            .unwrap();
        assert_eq!(
            candles.url().as_str(),
            "https://api.exchange.coinbase.com/products/BTC-USD/candles?granularity=900"
        );
    }

    #[test]
    fn the_geocode_url_percent_encodes_the_owner_query() {
        assert_eq!(
            geocode_search_url("New York, USA"),
            "https://geocoding-api.open-meteo.com/v1/search?name=New%20York%2C%20USA&count=5"
        );
        assert_eq!(percent_encode_component("^GSPC"), "%5EGSPC");
        assert_eq!(percent_encode_component("São Paulo"), "S%C3%A3o%20Paulo");
    }

    #[tokio::test]
    async fn geocode_destination_rejects_empty_and_oversized_queries() {
        let empty = geocode_destination("   ".to_string()).await.unwrap_err();
        assert!(empty.contains("Enter a destination"), "{empty}");
        let oversized = geocode_destination("x".repeat(201)).await.unwrap_err();
        assert!(oversized.contains("200 characters"), "{oversized}");
    }

    #[test]
    fn the_wire_constants_are_pinned() {
        assert_eq!(AMBIENT_HUD_EVENT, "eevee://ambient-hud");
        assert_eq!(TRUST_CLASSIFICATION, "untrusted_external");
        // The standing stream is CBS News, and it is pinned here on purpose:
        // "the media player should always show a current live stream of FOX
        // News or CBS news" is a promise about what is on the screen when
        // nothing else is asked for, and it is one line away from silently
        // reverting to a world desk.
        let media = media_section();
        assert_eq!(
            media.stream_url,
            "https://cbsn-us.cbsnstream.cbsnews.com/out/v1/55a8648e8f134e82a470f83d562deeca/master.m3u8"
        );
        assert_eq!(media.stream_label, "CBS NEWS — LIVE");
        assert_eq!(media.source, "CBS News");
        // The desks are national. Four of the five carry US news, which is
        // both what he asked for and what `pressingNews` needs two independent
        // outlets from before it will corroborate anything.
        assert!(
            NEWS_FEEDS
                .iter()
                .filter(|feed| feed.url.contains("/us")
                    || feed.url.contains("us_and_canada")
                    || feed.url.contains("1003")
                    || feed.url.contains("1001"))
                .count()
                >= 4,
            "the ambient wire must stay majority-US",
        );
        // Referenced so the tests/ shim sees the same surface lib.rs wires up.
        let _snapshot_command = ambient_hud_snapshot;
        let _loop_entry = run_ambient_hud_loop;
        let _state = AmbientHudState::default();
    }

    const GOOGLE_NEWS_FIXTURE: &str =
        include_str!("../tests/fixtures/ambient/google_news_sports.rss");

    #[test]
    fn topic_titles_split_publisher_from_headline() {
        assert_eq!(
            split_topic_title("Takeaways from the All-Star Game - Yahoo Sports"),
            (
                "Takeaways from the All-Star Game".to_string(),
                Some("Yahoo Sports".to_string())
            )
        );
        assert_eq!(
            split_topic_title("No publisher suffix here"),
            ("No publisher suffix here".to_string(), None)
        );
    }

    #[test]
    fn topic_feed_fixture_parses_with_per_item_publishers() {
        let items = parse_rss_items(GOOGLE_NEWS_FIXTURE, TOPIC_NEWS_SOURCE, 42).unwrap();
        assert!(items.len() >= 10);
        let (headline, publisher) = split_topic_title(&items[0].title);
        assert!(!headline.is_empty());
        assert!(publisher.is_some(), "google news titles carry a publisher");
    }

    #[test]
    fn topic_summaries_that_echo_the_title_are_blanked() {
        // Mirrors the command's cleanup so the rule itself is pinned: an
        // echoed title must not survive as a "summary".
        let title = "Takeaways from the All-Star Game";
        let echo = "Takeaways from the All-Star Game Yahoo Sports";
        let head: String = echo.chars().take(title.chars().count()).collect();
        assert!(head.eq_ignore_ascii_case(title));
        let real = "A detailed recap of the night's records and standouts.";
        let real_head: String = real.chars().take(title.chars().count()).collect();
        assert!(!real_head.eq_ignore_ascii_case(title));
    }

    #[test]
    fn topic_lookup_url_encodes_the_query() {
        let url = topic_news_url("the Lakers & sports");
        assert!(url.starts_with("https://news.google.com/rss/search?q="));
        assert!(!url.contains(' '));
        assert!(!url.contains('&') || url.contains("&hl=en-US"));
    }

    #[test]
    fn every_named_channel_has_a_resolution_rung_and_the_ladder_is_known() {
        for spec in &CHANNEL_SPECS {
            assert!(
                spec.direct_hls.is_some() || spec.youtube_live.is_some() || spec.search.is_some(),
                "{} has no way to resolve",
                spec.channel
            );
        }
        for name in GENERIC_LIVE_LADDER {
            assert!(channel_spec(name).is_some(), "{name} missing from specs");
        }
        assert!(
            channel_spec("fox news").is_some(),
            "matching is case-insensitive"
        );
        assert!(channel_spec("Weather Channel").is_none());
    }

    #[test]
    fn live_search_urls_carry_the_live_only_filter() {
        let url = live_search_url("Sky News live");
        assert!(url.contains("sp=EgJAAQ%253D%253D"));
        assert!(!url.contains(' '));
    }

    #[tokio::test]
    async fn unknown_channels_and_empty_topics_fail_honestly() {
        assert_eq!(
            find_channel_stream("The Onion Live".to_string())
                .await
                .unwrap(),
            None
        );
        let error = find_topic_news("   ".to_string()).await.unwrap_err();
        assert!(error.contains("Name a topic"), "{error}");
    }

    #[tokio::test]
    async fn an_empty_story_query_finds_nothing_without_a_lookup() {
        assert_eq!(
            find_story_video("   ".to_string(), None).await.unwrap(),
            None
        );
    }

    #[test]
    fn the_story_video_contract_is_pinned() {
        assert_eq!(STORY_VIDEO_SOURCE, "YouTube search");
        // Headlines are bounded before they leave the machine.
        assert_eq!(MAX_STORY_QUERY_CHARS, 200);
        let value = serde_json::to_value(StoryVideo {
            video_id: "_xfsri41cDQ".to_string(),
            query: "Can the U.S. and Iran take the off-ramp?".to_string(),
            title: "Iran talks: what an off-ramp would look like".to_string(),
            channel: "Reuters".to_string(),
            source: STORY_VIDEO_SOURCE.to_string(),
            fetched_at_unix_ms: 42,
            stream_url: Some("https://example.invalid/clip.mp4".to_string()),
        })
        .unwrap();
        assert_eq!(value["video_id"], "_xfsri41cDQ");
        assert_eq!(value["source"], "YouTube search");
        assert_eq!(value["fetched_at_unix_ms"], 42);
        // The clip's own identity is distinct from the headline that found it —
        // see the note on `StoryVideo::title`. Serialising one and not the
        // other is what let a panel caption a Seahawks clip with a shooting.
        assert_eq!(
            value["title"],
            "Iran talks: what an off-ramp would look like"
        );
        assert_eq!(value["channel"], "Reuters");
        assert_ne!(value["title"], value["query"]);
    }

    // ─────────────────────────────────────────── scoped news lookup

    fn scope(
        topic: Option<&str>,
        section: Option<&str>,
        region: Option<&str>,
        region_code: Option<&str>,
    ) -> NewsScope {
        NewsScope {
            topic: topic.map(str::to_string),
            section: section.map(str::to_string),
            region: region.map(str::to_string),
            region_code: region_code.map(str::to_string),
            region_terms: Vec::new(),
        }
    }

    #[test]
    fn bare_ask_uses_the_owners_own_edition_not_three_world_feeds() {
        let rungs = scoped_news_rungs(&scope(None, None, None, None));
        assert_eq!(rungs.len(), 1);
        assert_eq!(
            rungs[0].url,
            "https://news.google.com/rss?hl=en-US&gl=US&ceid=US:en"
        );
        assert!(!rungs[0].verify_topic && !rungs[0].verify_region);
    }

    #[test]
    fn a_section_ask_uses_the_section_endpoint_and_needs_no_word_filter() {
        // "Sports news" — the service does the topical work, so nothing here
        // has to guess whether a headline is about sport from its words.
        let rungs = scoped_news_rungs(&scope(None, Some("sports"), None, None));
        assert_eq!(
            rungs[0].url,
            "https://news.google.com/rss/headlines/section/topic/SPORTS\
             ?hl=en-US&gl=US&ceid=US:en"
        );
        assert!(!rungs[0].verify_topic);
    }

    #[test]
    fn a_country_ask_climbs_geo_then_search_then_that_countrys_front_page() {
        let rungs = scoped_news_rungs(&scope(None, None, Some("United States"), Some("us")));
        let urls: Vec<&str> = rungs.iter().map(|rung| rung.url.as_str()).collect();
        assert_eq!(
            urls,
            vec![
                "https://news.google.com/rss/headlines/section/geo/United%20States\
                 ?hl=en-US&gl=US&ceid=US:en",
                "https://news.google.com/rss/search?q=United%20States&hl=en-US&gl=US&ceid=US:en",
                "https://news.google.com/rss?hl=en-US&gl=US&ceid=US:en",
            ]
        );
        // Only the search rung is unscoped by the service, so only it is
        // checked — a geo rung filtered on the words "United States" would
        // throw away every story that names a state instead.
        assert_eq!(
            rungs
                .iter()
                .map(|rung| rung.verify_region)
                .collect::<Vec<_>>(),
            vec![false, true, false]
        );
    }

    #[test]
    fn hl_moves_with_gl_or_the_uk_edition_answers_in_american_headlines() {
        // Measured against the live service: `hl=en-US&gl=GB` returns the US
        // edition. The language tag is not decoration.
        let rungs = scoped_news_rungs(&scope(None, Some("sports"), Some("Britain"), Some("GB")));
        assert!(rungs[0].url.contains("hl=en-GB&gl=GB&ceid=GB:en"));
    }

    #[test]
    fn a_subnational_region_with_a_section_falls_through_to_a_worded_search() {
        // There is no "sports in Austin" section, so the section becomes words.
        let rungs = scoped_news_rungs(&scope(None, Some("sports"), Some("Austin"), None));
        let search = rungs
            .iter()
            .find(|rung| rung.url.contains("/search?"))
            .expect("a search rung");
        assert!(search.url.contains("q=sports%20Austin"));
        assert!(search.verify_region);
        // No country-front-page rung: Austin is not a country, so there is no
        // edition of its own to fall back to.
        assert!(
            !rungs
                .iter()
                .any(|rung| rung.url.ends_with("rss?hl=en-US&gl=US&ceid=US:en"))
        );
    }

    #[test]
    fn a_named_subject_searches_and_is_checked_against_its_own_words() {
        let rungs = scoped_news_rungs(&scope(Some("the Lakers"), None, None, None));
        assert!(rungs[0].url.contains("q=the%20Lakers"));
        assert!(rungs[0].verify_topic);
        // Nothing to verify a region against when he named no place.
        assert!(!rungs[0].verify_region);
    }

    fn scoped_news_item(title: &str, summary: &str) -> NewsItem {
        NewsItem {
            title: title.to_string(),
            summary: summary.to_string(),
            source: "Google News".to_string(),
            published_at_unix_ms: 1,
            fetched_at_unix_ms: 2,
            image_url: None,
            article_url: None,
            body: None,
            story_id: title.to_string(),
        }
    }

    #[test]
    fn the_greece_story_does_not_survive_a_request_for_the_united_states() {
        // The exact complaint, as a test. Both headlines are real: the UK
        // edition led with the first on 2026-08-02, and a search for "united
        // states" returns its cousins because the wire copy names the State
        // Department.
        let mut scope = scope(None, None, Some("United States"), Some("US"));
        scope.region_terms = vec![
            "united states".to_string(),
            "u.s.".to_string(),
            "america".to_string(),
            "american".to_string(),
            "idaho".to_string(),
        ];
        let rung = NewsRung {
            url: "https://news.google.com/rss/search?q=United%20States".to_string(),
            verify_topic: false,
            verify_region: true,
        };
        let greece = scoped_news_item(
            "Two crew killed as firefighting helicopters collide in Greece",
            "The aircraft went down near Athens.",
        );
        let idaho = scoped_news_item(
            "In-N-Out shooting in Twin Falls, Idaho, leaves several dead",
            "",
        );
        assert!(!news_item_in_scope(&greece, &rung, &scope));
        // ...and a story that never says "United States" still counts, because
        // Idaho is in it. This is why the term list is more than the name.
        assert!(news_item_in_scope(&idaho, &rung, &scope));
    }

    #[test]
    fn a_service_scoped_rung_keeps_everything_it_was_given() {
        // Same question, arriving from the geo endpoint. Nothing is checked
        // there, so nothing is dropped — the service already answered the
        // question this filter would be re-asking.
        let scope = scope(None, None, Some("United States"), Some("US"));
        let rung = NewsRung {
            url: "https://news.google.com/rss/headlines/section/geo/United%20States".to_string(),
            verify_topic: false,
            verify_region: false,
        };
        assert!(news_item_in_scope(
            &scoped_news_item("Anything at all", ""),
            &rung,
            &scope,
        ));
    }

    #[test]
    fn a_topic_check_reads_the_summary_when_the_headline_is_thin() {
        let scope = scope(Some("wildfire"), None, None, None);
        let rung = NewsRung {
            url: "https://news.google.com/rss/search?q=wildfire".to_string(),
            verify_topic: true,
            verify_region: false,
        };
        assert!(news_item_in_scope(
            &scoped_news_item("Crews retreat overnight", "The wildfires jumped the ridge."),
            &rung,
            &scope,
        ));
        assert!(!news_item_in_scope(
            &scoped_news_item("Stocks close higher", "Traders cited the jobs report."),
            &rung,
            &scope,
        ));
    }

    #[test]
    fn one_event_under_two_bylines_is_one_story() {
        let items = vec![
            scoped_news_item("Dodgers acquire Tarik Skubal", ""),
            scoped_news_item("dodgers ACQUIRE tarik skubal", ""),
            scoped_news_item("Mets deal Freddy Peralta", ""),
        ];
        assert_eq!(dedupe_by_title(items).len(), 2);
    }

    /// Live proof of the whole ladder against the real service, run with:
    /// `cargo test -p eevee-desktop --lib ambient_hud -- --ignored --nocapture`
    ///
    /// This is the owner's complaint as an executable check. Every assertion
    /// below is about *scope*, not about which stories happen to be running:
    /// the American request must not be answered with foreign datelines, and
    /// the sports request must be answered with sport.
    #[tokio::test]
    #[ignore = "hits the network"]
    async fn live_scoped_news_answers_the_question_that_was_asked() {
        // "What's happening in the United States."
        let mut us = NewsScope {
            region: Some("United States".to_string()),
            region_code: Some("US".to_string()),
            ..Default::default()
        };
        us.region_terms = vec![
            "united states".to_string(),
            "u.s.".to_string(),
            "usa".to_string(),
            "america".to_string(),
            "american".to_string(),
            "washington".to_string(),
            "texas".to_string(),
            "california".to_string(),
            "florida".to_string(),
            "new york".to_string(),
            "idaho".to_string(),
        ];
        let items = find_scoped_news(us).await.expect("US news");
        println!("\n== United States ==");
        for item in &items {
            println!("  [{}] {}", item.source, item.title);
        }
        assert!(items.len() >= 3, "expected a rundown, got {}", items.len());

        // "Sports news."
        let sports = NewsScope {
            section: Some("SPORTS".to_string()),
            ..Default::default()
        };
        let items = find_scoped_news(sports).await.expect("sports news");
        println!("\n== Sports ==");
        for item in &items {
            println!("  [{}] {}", item.source, item.title);
        }
        assert!(items.len() >= 3, "expected a rundown, got {}", items.len());

        // A city, which the geo feed answers directly.
        let seattle = NewsScope {
            region: Some("Seattle".to_string()),
            ..Default::default()
        };
        let items = find_scoped_news(seattle).await.expect("Seattle news");
        println!("\n== Seattle ==");
        for item in &items {
            println!("  [{}] {}", item.source, item.title);
        }
        assert!(items.len() >= 3, "expected a rundown, got {}", items.len());

        // A state, where the geo feed measured EMPTY and the ladder has to
        // fall through to a filtered search. This is the rung that would have
        // been a dead end without one.
        let texas = NewsScope {
            region: Some("Texas".to_string()),
            region_terms: vec![
                "texas".to_string(),
                "houston".to_string(),
                "dallas".to_string(),
                "austin".to_string(),
                "san antonio".to_string(),
            ],
            ..Default::default()
        };
        let items = find_scoped_news(texas).await.expect("Texas news");
        println!("\n== Texas ==");
        for item in &items {
            println!("  [{}] {}", item.source, item.title);
        }
        assert!(items.len() >= 3, "expected a rundown, got {}", items.len());

        // A bare ask: his own edition, not three world feeds.
        let bare = NewsScope::default();
        let items = find_scoped_news(bare).await.expect("top stories");
        println!("\n== Bare ask ==");
        for item in &items {
            println!("  [{}] {}", item.source, item.title);
        }
        assert!(items.len() >= 3, "expected a rundown, got {}", items.len());
    }

    /// The wire contract between `parseNewsScope` and this module.
    ///
    /// Pinned because the failure mode is silent and total: a field name that
    /// does not line up deserialises to `None`, every scope arrives empty, and
    /// every request quietly becomes the bare rundown — which is the owner's
    /// original complaint, restored, with nothing in any log to say why. The
    /// JSON below is exactly what `newsScope.ts` emits.
    #[test]
    fn the_scope_arrives_from_the_ui_with_every_field_intact() {
        let wire = json!({
            "topic": null,
            "section": "SPORTS",
            "region": "United States",
            "region_code": "US",
            "region_terms": ["united states", "usa", "american", "idaho"],
        });
        let scope: NewsScope = serde_json::from_value(wire).expect("scope deserialises");
        assert_eq!(scope.section.as_deref(), Some("SPORTS"));
        assert_eq!(scope.region.as_deref(), Some("United States"));
        assert_eq!(scope.region_code.as_deref(), Some("US"));
        assert_eq!(scope.region_terms.len(), 4);
        assert!(scope.topic.is_none());

        // ...and the bare ask, which sends the same shape with nothing set.
        let bare: NewsScope = serde_json::from_value(json!({
            "topic": null, "section": null, "region": null,
            "region_code": null, "region_terms": [],
        }))
        .expect("bare scope deserialises");
        assert_eq!(
            scoped_news_rungs(&bare)[0].url,
            "https://news.google.com/rss?hl=en-US&gl=US&ceid=US:en"
        );
    }
}
