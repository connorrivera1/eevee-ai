/**
 * The bar a story has to clear to be worth interrupting him with.
 *
 * # His words
 *
 * > "Any PRESSING news only happening in the united states. Pressing meaning
 * > 'You should definitely know about this' instead of 'Nice to know when you
 * > view the news later'."
 *
 * That is a judgement, and the honest way to make it in code is to require
 * EVIDENCE rather than to guess from a headline's tone. Three signals, and a
 * story needs recency plus one of the other two:
 *
 * 1. **Recency.** Anything older than a few hours he has either seen or can
 *    read later by definition. This is the necessary condition, not a bonus.
 * 2. **Corroboration.** The same story carried by two independent outlets is
 *    the single strongest available signal that it is not one desk's filler.
 *    The life-safety gate in `quietHours` reaches for corroboration for the
 *    same reason, and against the same failure: one source shouting is not
 *    evidence.
 * 3. **Consequence.** A short, inspectable list of the words that mark a story
 *    as something that CHANGES something for people — not words that mark it as
 *    dramatic. "Slams", "blasts" and "erupts" are tabloid verbs and are
 *    deliberately absent.
 *
 * Nothing clears the bar on tone alone, and if nothing clears it the caller
 * says nothing at all. An opening with no news beat is the correct opening most
 * mornings.
 */

import type { AmbientNewsItem } from "./ambientHud";

/** How recent a story must be to count as pressing at all. */
export const PRESSING_WINDOW_MS = 6 * 60 * 60_000;

/** The most he is ever told at once. */
export const MAX_PRESSING_STORIES = 2;

/**
 * Words that mark a story as consequential rather than merely dramatic.
 *
 * Kept short and readable on purpose: "what can interrupt me" should be a
 * question with an answer he can check, not an emergent property of a scoring
 * function. Adding to this list should feel like a decision.
 */
const CONSEQUENCE = [
  "emergency",
  "evacuat*",
  "recall*",
  "shutdown",
  "shut down",
  "outage",
  "strik*",
  "ruling",
  "supreme court",
  "indict*",
  "tariff",
  "shoot*",
  "hurricane",
  "wildfire",
  "earthquake",
  "flood*",
  "explosion",
  "derail*",
  "ground stop",
  "state of emergency",
  "martial law",
  "recession",
  "rate cut",
  "rate hike",
  "layoff",
  "bankrupt*",
];

/**
 * Words that place a story in the United States.
 *
 * Deliberately generous — a national outlet reporting on Congress does not say
 * "in the United States" — and deliberately not a country-exclusion list, which
 * would drop a US story that happened to mention another country.
 */
const UNITED_STATES = [
  "u.s.",
  "us",
  "usa",
  "united states",
  "america",
  "american",
  "washington",
  "white house",
  "congress",
  "congressman",
  "congresswoman",
  "senate",
  "senator",
  "house",
  "supreme court",
  "pentagon",
  "federal",
  "fbi",
  "cdc",
  "faa",
  "fema",
  "fed",
  "wall street",
  // A story datelined Toledo is a United States story, and nothing above says
  // so — the first run against his real feeds put an Ohio congresswoman's crash
  // through only because the summary happened to say "congresswoman".
  "alabama", "alaska", "arizona", "arkansas", "california", "colorado",
  "connecticut", "delaware", "florida", "georgia", "hawaii", "idaho",
  "illinois", "indiana", "iowa", "kansas", "kentucky", "louisiana", "maine",
  "maryland", "massachusetts", "michigan", "minnesota", "mississippi",
  "missouri", "montana", "nebraska", "nevada", "hampshire", "jersey",
  "mexico", "york", "carolina", "dakota", "ohio", "oklahoma", "oregon",
  "pennsylvania", "rhode island", "tennessee", "texas", "utah", "vermont",
  "virginia", "wisconsin", "wyoming",
];

/**
 * Words that mark a story as something that MIGHT happen.
 *
 * The bar is "you should definitely know about this", and a proposal is not
 * that however consequential it would be if it passed. The first run of this
 * filter against his real feeds led with "AI kill switch bill could shut down
 * rogue models" — a bill, in committee, matching "shut down". That is the
 * "nice to know when you view the news later" case in his own words, and it is
 * the single most common way a consequence list produces a false alarm.
 *
 * Checked against the TITLE only. A summary reaches for conditional grammar
 * when describing what a real event may lead to, and that must not disqualify
 * the event itself.
 */
const PROSPECTIVE = [
  "bill",
  "could",
  "would",
  "may",
  "might",
  "plans",
  "proposal",
  "proposes",
  "proposed",
  "urges",
  "considers",
  "considering",
  "weighs",
  "weighing",
  "calls",
  "seeks",
  "aims",
  "expected",
  "set",
  "threatens",
  "warns",
  "predicts",
  "forecast",
];

/** Lowercased title + summary, for matching. */
function haystack(item: AmbientNewsItem): string {
  return `${item.title} ${item.summary ?? ""}`.toLowerCase();
}

/**
 * Whether a marker appears in the text as a WORD.
 *
 * `includes` was the first version and it was wrong in a way only real feeds
 * showed: the marker `"us "` matched the tail of "campus ", "various ",
 * "bonus " and "focus ", so a large share of world news read as American. Any
 * marker containing a space or a dot still has to match literally — "u.s." and
 * "wall street" are not single words — so those keep substring matching, which
 * is safe because they are long enough not to collide.
 */
function mentions(text: string, marker: string): boolean {
  // A trailing `*` marks a STEM: it must begin a word, and may run on. Written
  // out rather than inferred, because neither blanket rule is right — matching
  // every marker as a prefix turns "us" into "usual", "user" and "using", and
  // matching every marker as a whole word loses "evacuations", "indicted",
  // "derailed" and "bankruptcy", which is five of the seven consequence
  // headlines this list exists to catch.
  if (marker.endsWith("*")) return new RegExp(`\\b${marker.slice(0, -1)}[a-z]*`).test(text);
  if (/[^a-z]/.test(marker)) return text.includes(marker);
  // Also catches plurals and possessives: "senators", "Eevee's".
  return new RegExp(`\\b${marker}(s|es|'s)?\\b`).test(text);
}

/** The words a headline is actually about, for comparing two headlines. */
function significantWords(title: string): Set<string> {
  return new Set(
    title
      .toLowerCase()
      .replace(/[^a-z0-9\s]/g, " ")
      .split(/\s+/)
      .filter((word) => word.length > 3),
  );
}

/**
 * Whether two headlines are covering the same event.
 *
 * Word overlap rather than string similarity: two desks write the same story
 * with different verbs and the same nouns, and the nouns are the story.
 */
export function sameStory(left: string, right: string): boolean {
  const a = significantWords(left);
  const b = significantWords(right);
  if (a.size === 0 || b.size === 0) return false;
  let shared = 0;
  for (const word of a) if (b.has(word)) shared += 1;
  return shared >= 2 && shared / Math.min(a.size, b.size) >= 0.4;
}

/** Is this story about something happening in the United States? */
export function isUnitedStates(item: AmbientNewsItem): boolean {
  const text = haystack(item);
  return UNITED_STATES.some((marker) => mentions(text, marker));
}

/** Does this story name something with consequences? */
export function hasConsequence(item: AmbientNewsItem): boolean {
  const text = haystack(item);
  return CONSEQUENCE.some((marker) => mentions(text, marker));
}

/**
 * Is this a story about something that has not happened?
 *
 * Titles only — see the note on `PROSPECTIVE`.
 */
export function isProspective(item: AmbientNewsItem): boolean {
  const title = item.title.toLowerCase();
  return PROSPECTIVE.some((marker) => mentions(title, marker));
}

/**
 * The stories he should definitely know about, or none.
 *
 * `items` may come from several feeds at once — corroboration is counted across
 * whatever it is given, so handing it one feed's worth means only the
 * consequence route can fire, which is the correct degradation rather than a
 * silent one.
 */
export function pressingStories(
  items: readonly AmbientNewsItem[],
  nowUnixMs: number,
): AmbientNewsItem[] {
  const recent = items.filter((item) => {
    const at = item.published_at_unix_ms;
    // No timestamp is not evidence of freshness. A feed that stopped stamping
    // its items must not become a feed that is always breaking news.
    if (typeof at !== "number" || !Number.isFinite(at)) return false;
    return nowUnixMs - at <= PRESSING_WINDOW_MS && at <= nowUnixMs + 60_000;
  });

  // American, and about something that actually happened.
  const american = recent.filter((item) => isUnitedStates(item) && !isProspective(item));

  const chosen: AmbientNewsItem[] = [];
  for (const item of american) {
    // Corroborated by a DIFFERENT outlet — the same wire copy republished by
    // one desk under two feeds is one source, not two.
    const corroborated = recent.some(
      (other) =>
        other !== item
        && other.source !== item.source
        && sameStory(other.title, item.title),
    );
    if (!corroborated && !hasConsequence(item)) continue;
    // One line per event, not one per outlet.
    if (chosen.some((already) => sameStory(already.title, item.title))) continue;
    chosen.push(item);
    if (chosen.length === MAX_PRESSING_STORIES) break;
  }
  return chosen;
}
