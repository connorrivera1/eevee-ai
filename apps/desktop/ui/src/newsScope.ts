// What did he actually ask for the news *about*?
//
// The owner, 2026-08-02: "When I ask for things happening in the united
// states, it should only show me things happening in the united states. If
// it's about sports, it's about sports, not some random shit happening in
// greece."
//
// Both failures had the same shape. The news ladder could tell a request for
// the news from a request for something else, and it could pull a free-text
// *subject* out of the sentence — but it had no idea what a **place** was, and
// it fed whatever it extracted to a search engine that answers "united states"
// with every story on the planet that says those words. A Greek wildfire the
// State Department commented on is a perfect match for that query and a
// complete failure of the request.
//
// So the sentence is read into three separate things, because the fetch
// treats them as three separate things (see `scoped_news_rungs` in
// `ambient_hud.rs`):
//
//   * a **section** — one of the eight subjects Google publishes a feed for.
//     "Sports news" resolves here, and that is what makes it actually about
//     sport: the service does the topical work and no headline-word guess is
//     involved.
//   * a **region** — a country (with its ISO code, so the request can be made
//     against that country's own edition) or any other place name, which goes
//     to the geo feed.
//   * a **topic** — free text for everything else, "the Lakers", "the port
//     strike". Only this rung searches, and only this rung is checked
//     word-by-word.
//
// Pure and deterministic, for the same reason as `storyLocation` and
// `coverageRequest`: this decides what is fetched and where the globe flies,
// and a model call in that path is one more place to invent a country.

import { isBareNewsRequest } from "./coverageRequest";
import { detectNewsTopic } from "./jarvisHudModel";

/** The eight sections Google News publishes a feed for. */
export type NewsSection =
  | "WORLD"
  | "NATION"
  | "BUSINESS"
  | "TECHNOLOGY"
  | "ENTERTAINMENT"
  | "SPORTS"
  | "SCIENCE"
  | "HEALTH";

/**
 * The sections, as data, so a section named by Eevee can be checked against
 * them at runtime.
 *
 * `NewsSection` is a compile-time union and she names a section in a JSON
 * string, which the type system cannot narrow on its own. Derived from the
 * same list rather than written twice: the `satisfies` keeps it honest, so
 * adding a section to the union and forgetting this fails the build.
 */
export const NEWS_SECTIONS = [
  "WORLD",
  "NATION",
  "BUSINESS",
  "TECHNOLOGY",
  "ENTERTAINMENT",
  "SPORTS",
  "SCIENCE",
  "HEALTH",
] as const satisfies readonly NewsSection[];

/**
 * The scope of one news request.
 *
 * Field names are snake_case because this crosses to Rust verbatim — the
 * `NewsScope` struct `find_scoped_news` deserialises is this shape, and a
 * translation layer between them would be a third place for the two to drift.
 */
export interface NewsScope {
  topic: string | null;
  section: NewsSection | null;
  region: string | null;
  region_code: string | null;
  /**
   * Words that prove a story belongs to the region.
   *
   * Sent along rather than derived on the Rust side because the gazetteer
   * that reads the place out of the sentence lives here, and one list is
   * better than two that have to agree. Includes the country's short forms
   * and demonym, and for a federation its states — without them, "In-N-Out
   * shooting in Twin Falls, Idaho" fails a United States filter for never
   * saying "United States".
   */
  region_terms: string[];
}

export const EMPTY_NEWS_SCOPE: NewsScope = {
  topic: null,
  section: null,
  region: null,
  region_code: null,
  region_terms: [],
};

/**
 * Section keywords.
 *
 * Deliberately only words that *are* the subject rather than words that fall
 * under it: "sports" is a section, "the Lakers" is a topic. Mapping teams,
 * companies and people to sections would be a taxonomy that is wrong the
 * first time he names something new, and the topic path already handles them
 * by searching for exactly what he said.
 */
const SECTION_WORDS: [RegExp, NewsSection][] = [
  [/\bsports?\b|\bathletics\b/i, "SPORTS"],
  [/\b(?:business|finance|financial|markets?|economy|economic)\b/i, "BUSINESS"],
  [/\b(?:tech|technology|ai news|software|startups?)\b/i, "TECHNOLOGY"],
  [/\b(?:entertainment|celebrity|celebrities|hollywood|showbiz)\b/i, "ENTERTAINMENT"],
  [/\b(?:science|scientific|space|research)\b/i, "SCIENCE"],
  [/\b(?:health|healthcare|medical|medicine)\b/i, "HEALTH"],
  [/\b(?:world|international|global|foreign|abroad|overseas)\b/i, "WORLD"],
  [/\b(?:national|domestic|politics|political)\b/i, "NATION"],
];

/** A country Google publishes an edition for, and how a story names it. */
interface CountrySpec {
  /** Canonical name, as the geo feed and the geocoder both spell it. */
  name: string;
  code: string;
  /** Every way he might say it, and every way a headline might. */
  aliases: string[];
}

/**
 * The fifty states, plus the district.
 *
 * Here rather than in a general gazetteer because they exist for exactly one
 * purpose: proving a headline is American when it never says so. American
 * newsrooms write "Idaho", not "Idaho, United States", so a filter that only
 * knows the country's name throws away most of the country's news.
 */
const US_STATES = [
  "alabama", "alaska", "arizona", "arkansas", "california", "colorado",
  "connecticut", "delaware", "florida", "georgia", "hawaii", "idaho",
  "illinois", "indiana", "iowa", "kansas", "kentucky", "louisiana", "maine",
  "maryland", "massachusetts", "michigan", "minnesota", "mississippi",
  "missouri", "montana", "nebraska", "nevada", "new hampshire", "new jersey",
  "new mexico", "new york", "north carolina", "north dakota", "ohio",
  "oklahoma", "oregon", "pennsylvania", "rhode island", "south carolina",
  "south dakota", "tennessee", "texas", "utah", "vermont", "virginia",
  "washington", "west virginia", "wisconsin", "wyoming",
  "district of columbia",
];

/**
 * Countries, with the code that selects their edition.
 *
 * Not the full ISO list: this only needs the countries a headline in English
 * is likely to be about, and every entry is one more chance for a common word
 * to be read as a place. "Chad", "Georgia", "Jordan" and "Turkey" are all here
 * and all also ordinary English words or names — which is why the matcher
 * below requires a locative preposition or an explicit news phrasing rather
 * than matching a bare mention.
 */
const COUNTRIES: CountrySpec[] = [
  {
    name: "United States",
    code: "US",
    aliases: [
      "united states", "united states of america", "the us", "the u.s.",
      "u.s.", "u.s.a.", "usa", "america", "the states", "stateside", "us",
    ],
  },
  {
    name: "United Kingdom",
    code: "GB",
    aliases: [
      "united kingdom", "the uk", "u.k.", "britain", "great britain",
      "england", "scotland", "wales", "northern ireland",
    ],
  },
  { name: "Canada", code: "CA", aliases: ["canada"] },
  { name: "Mexico", code: "MX", aliases: ["mexico"] },
  { name: "Brazil", code: "BR", aliases: ["brazil"] },
  { name: "Argentina", code: "AR", aliases: ["argentina"] },
  { name: "France", code: "FR", aliases: ["france"] },
  { name: "Germany", code: "DE", aliases: ["germany"] },
  { name: "Italy", code: "IT", aliases: ["italy"] },
  { name: "Spain", code: "ES", aliases: ["spain"] },
  { name: "Portugal", code: "PT", aliases: ["portugal"] },
  { name: "Netherlands", code: "NL", aliases: ["netherlands", "holland"] },
  { name: "Belgium", code: "BE", aliases: ["belgium"] },
  { name: "Switzerland", code: "CH", aliases: ["switzerland"] },
  { name: "Austria", code: "AT", aliases: ["austria"] },
  { name: "Ireland", code: "IE", aliases: ["ireland"] },
  { name: "Norway", code: "NO", aliases: ["norway"] },
  { name: "Sweden", code: "SE", aliases: ["sweden"] },
  { name: "Denmark", code: "DK", aliases: ["denmark"] },
  { name: "Finland", code: "FI", aliases: ["finland"] },
  { name: "Poland", code: "PL", aliases: ["poland"] },
  { name: "Ukraine", code: "UA", aliases: ["ukraine"] },
  { name: "Russia", code: "RU", aliases: ["russia"] },
  { name: "Greece", code: "GR", aliases: ["greece"] },
  { name: "Turkey", code: "TR", aliases: ["turkey", "türkiye"] },
  { name: "Israel", code: "IL", aliases: ["israel"] },
  { name: "Egypt", code: "EG", aliases: ["egypt"] },
  { name: "Saudi Arabia", code: "SA", aliases: ["saudi arabia", "saudi"] },
  {
    name: "United Arab Emirates",
    code: "AE",
    aliases: ["united arab emirates", "uae", "dubai", "abu dhabi"],
  },
  { name: "Iran", code: "IR", aliases: ["iran"] },
  { name: "Iraq", code: "IQ", aliases: ["iraq"] },
  { name: "India", code: "IN", aliases: ["india"] },
  { name: "Pakistan", code: "PK", aliases: ["pakistan"] },
  { name: "China", code: "CN", aliases: ["china"] },
  { name: "Japan", code: "JP", aliases: ["japan"] },
  { name: "South Korea", code: "KR", aliases: ["south korea", "korea"] },
  { name: "Australia", code: "AU", aliases: ["australia"] },
  { name: "New Zealand", code: "NZ", aliases: ["new zealand"] },
  { name: "South Africa", code: "ZA", aliases: ["south africa"] },
  { name: "Nigeria", code: "NG", aliases: ["nigeria"] },
  { name: "Kenya", code: "KE", aliases: ["kenya"] },
  { name: "Philippines", code: "PH", aliases: ["philippines"] },
  { name: "Indonesia", code: "ID", aliases: ["indonesia"] },
  { name: "Vietnam", code: "VN", aliases: ["vietnam"] },
  { name: "Thailand", code: "TH", aliases: ["thailand"] },
  { name: "Singapore", code: "SG", aliases: ["singapore"] },
  { name: "Colombia", code: "CO", aliases: ["colombia"] },
  { name: "Chile", code: "CL", aliases: ["chile"] },
  { name: "Peru", code: "PE", aliases: ["peru"] },
  { name: "Venezuela", code: "VE", aliases: ["venezuela"] },
  { name: "Cuba", code: "CU", aliases: ["cuba"] },
  { name: "Taiwan", code: "TW", aliases: ["taiwan"] },
  { name: "Czechia", code: "CZ", aliases: ["czechia", "czech republic"] },
  { name: "Hungary", code: "HU", aliases: ["hungary"] },
  { name: "Romania", code: "RO", aliases: ["romania"] },
];

/**
 * Demonyms and other words that put a story in a country without naming it.
 *
 * Only where the adjective is unambiguous. "Chinese", "Russian" and "Israeli"
 * are; "Turkey" the bird and "Jordan" the surname are exactly why the country
 * matcher needs the locative context it demands below.
 */
const DEMONYMS: Record<string, string[]> = {
  US: [
    "american", "americans", "washington", "white house", "congress",
    "pentagon", "supreme court", ...US_STATES,
  ],
  GB: ["british", "briton", "britons", "london", "westminster", "downing street"],
  CA: ["canadian", "canadians", "ottawa", "toronto"],
  MX: ["mexican", "mexicans"],
  BR: ["brazilian", "brazilians"],
  FR: ["french", "paris", "parisian"],
  DE: ["german", "germans", "berlin"],
  IT: ["italian", "italians", "rome"],
  ES: ["spanish", "spaniards", "madrid"],
  NL: ["dutch", "amsterdam"],
  IE: ["irish", "dublin"],
  UA: ["ukrainian", "ukrainians", "kyiv", "kiev"],
  RU: ["russian", "russians", "moscow", "kremlin"],
  GR: ["greek", "greeks", "athens"],
  IL: ["israeli", "israelis", "jerusalem", "tel aviv", "gaza"],
  IR: ["iranian", "iranians", "tehran"],
  IN: ["indian", "indians", "delhi", "new delhi", "mumbai"],
  CN: ["chinese", "beijing", "shanghai"],
  JP: ["japanese", "tokyo"],
  KR: ["korean", "koreans", "seoul"],
  AU: ["australian", "australians", "sydney", "canberra"],
  NZ: ["new zealander", "wellington", "auckland"],
  ZA: ["south african", "johannesburg", "pretoria"],
  NG: ["nigerian", "nigerians", "lagos", "abuja"],
  EG: ["egyptian", "egyptians", "cairo"],
  TR: ["turkish", "ankara", "istanbul"],
  PK: ["pakistani", "islamabad"],
  PH: ["filipino", "manila"],
  ID: ["indonesian", "jakarta"],
  VN: ["vietnamese", "hanoi"],
  TH: ["thai", "bangkok"],
  TW: ["taiwanese", "taipei"],
  PL: ["polish", "warsaw"],
  SE: ["swedish", "stockholm"],
  NO: ["norwegian", "oslo"],
  DK: ["danish", "copenhagen"],
  FI: ["finnish", "helsinki"],
};

/**
 * Prepositions that put a place after them, plus the possessive phrasings he
 * actually uses ("US news", "Texas headlines").
 *
 * A bare mention is not enough and that is the entire safety property here.
 * "Turkey prices are up before Thanksgiving" must not become a request for
 * Turkish news, and it will not, because "turkey" appears with no locative
 * context and no news noun attached.
 */
const LOCATIVE_LEAD =
  String.raw`(?:in|from|across|around|throughout|within|inside|over\s+in|out\s+of|about)\s+(?:the\s+)?`;

const NEWS_NOUN = String.raw`(?:news|headlines?|stories|storys|rundown|briefing|updates?)`;

/**
 * Aliases that are also ordinary English and may only be read as a place when
 * they modify a news noun.
 *
 * "us" is the whole list and it earns its place twice over: he genuinely says
 * "US news", and he genuinely says "give us the news". The possessive form
 * separates them, and the verb guard below catches the rest.
 */
const POSSESSIVE_ONLY_ALIASES = new Set(["us"]);

/**
 * Verbs that take an indirect object, which is what "us" is after them.
 *
 * "Give us news from home" is not a request for American news, and without
 * this it was one.
 */
const INDIRECT_OBJECT_VERB = /\b(?:give|show|tell|get|bring|find|read|send|hand|play)\s+$/iu;

function escapeForRegex(value: string): string {
  return value.replace(/[.*+?^${}()|[\]\\]/gu, "\\$&");
}

/**
 * Does the text name this alias in a way that means "the place"?
 *
 * Two shapes count, and nothing else does: the alias sits after a locative
 * preposition ("what's happening **in** the United States"), or it directly
 * modifies a news noun ("**US** news", "**Texas** headlines"). A bare mention
 * is never enough — "why are turkey prices up" must not become Turkish news.
 */
function namesRegion(text: string, alias: string): boolean {
  const escaped = escapeForRegex(alias);
  if (!POSSESSIVE_ONLY_ALIASES.has(alias)) {
    const locative = new RegExp(`${LOCATIVE_LEAD}${escaped}\\b`, "iu");
    if (locative.test(text)) return true;
  }
  // One optional word may sit between the place and the news noun, because
  // that is where the section goes: "US **sports** news" is the single most
  // likely way he combines the two, and requiring them adjacent lost it.
  const possessive = new RegExp(
    `\\b${escaped}\\s+(?:[\\p{L}]+\\s+)?${NEWS_NOUN}\\b`,
    "iu",
  );
  const found = possessive.exec(text);
  if (found === null) return false;
  return !INDIRECT_OBJECT_VERB.test(text.slice(0, found.index));
}

interface RegionMatch {
  name: string;
  code: string | null;
  terms: string[];
  /** How specific the match was, so a longer alias beats a shorter one. */
  weight: number;
}

function countryMatch(text: string): RegionMatch | null {
  let best: RegionMatch | null = null;
  for (const country of COUNTRIES) {
    for (const alias of country.aliases) {
      if (!namesRegion(text, alias)) continue;
      const weight = alias.length;
      if (best !== null && best.weight >= weight) continue;
      best = {
        name: country.name,
        code: country.code,
        terms: [
          ...country.aliases,
          ...(DEMONYMS[country.code] ?? []),
        ],
        weight,
      };
    }
  }
  return best;
}

/**
 * A US state named on its own — "what's going on in Texas".
 *
 * Kept out of the country table because the answer is different: the region
 * is the state (so the geo feed is asked about Texas, not about America), but
 * the edition is still American.
 */
function stateMatch(text: string): RegionMatch | null {
  let best: RegionMatch | null = null;
  for (const state of US_STATES) {
    if (!namesRegion(text, state)) continue;
    if (best !== null && best.weight >= state.length) continue;
    best = { name: titleCase(state), code: null, terms: [state], weight: state.length };
  }
  return best;
}

function titleCase(value: string): string {
  return value
    .split(" ")
    .map((word) => word.charAt(0).toUpperCase() + word.slice(1))
    .join(" ");
}

/**
 * Words that follow a locative preposition without being a place.
 *
 * "What's happening in the world" is the general ask, not a request for a
 * country called The World, and "what's going on in sports" is a section.
 */
const NOT_A_REGION =
  /^(?:the\s+)?(?:world|news|sports?|business|tech|technology|politics|entertainment|science|health|markets?|general|america\s+today)$/i;

/**
 * A place he named that is not on any list — a city, a county, a region.
 *
 * Taken from the words after a locative preposition, capitalisation ignored
 * because this is a *spoken* transcript as often as a typed one and dictation
 * lowercases place names constantly. The geo feed resolves what this proposes,
 * and an unresolvable phrase costs one empty rung, not a wrong answer.
 */
const LOOSE_REGION =
  /\b(?:happening|going\s+on|news|headlines|stories|updates?)\b[^.?!]*?\b(?:in|from|around|across)\s+(?:the\s+)?([\p{L}][\p{L}\s'.-]{1,40}?)(?:\s*[?.!,]|$)/iu;

function looseRegion(text: string): RegionMatch | null {
  const found = LOOSE_REGION.exec(text)?.[1]?.trim();
  if (found === undefined || found === "") return null;
  if (NOT_A_REGION.test(found)) return null;
  // A trailing time word is not part of the place: "in Austin today".
  const cleaned = found
    .replace(/\s+(?:today|tonight|right\s+now|now|currently|lately|recently)$/iu, "")
    .trim();
  if (cleaned === "" || NOT_A_REGION.test(cleaned)) return null;
  return { name: cleaned, code: null, terms: [cleaned.toLowerCase()], weight: 1 };
}

function detectSection(text: string): NewsSection | null {
  for (const [pattern, section] of SECTION_WORDS) {
    if (pattern.test(text)) return section;
  }
  return null;
}

/**
 * Read a news request into the three things the fetch treats separately.
 *
 * Every field may be null, and all-null is a real answer: it means "the news",
 * which is his own edition's front page.
 */
export function parseNewsScope(text: string): NewsScope {
  const trimmed = text.trim();
  if (trimmed === "") return { ...EMPTY_NEWS_SCOPE };

  const region = countryMatch(trimmed) ?? stateMatch(trimmed) ?? looseRegion(trimmed);
  const section = detectSection(trimmed);

  // The free-text subject, if there is one left once the place and the section
  // are accounted for. `detectNewsTopic` already knows how to find the subject
  // of a news sentence; what it cannot do is tell a subject from a place, which
  // is why its answer is checked against both above rather than trusted.
  //
  // A bare "pull up the news" is checked first for the reason it is checked
  // first in the command ladder: `detectNewsTopic` captures whatever precedes
  // the word "news", so that sentence yields the topic **"pull up the"** and
  // Eevee goes looking for stories about a verb phrase.
  let topic: string | null = null;
  const detected = isBareNewsRequest(trimmed) ? null : detectNewsTopic(trimmed);
  if (detected !== null) {
    const lower = detected.toLowerCase().trim();
    const isRegion = region !== null
      && (lower === region.name.toLowerCase()
        || region.terms.includes(lower)
        || lower.includes(region.name.toLowerCase()));
    const isSection = section !== null && detectSection(lower) === section
      // ...but only when the section words are ALL it is. "sports betting
      // legislation" contains "sports" and is not the sports section.
      && lower.split(/\s+/u).length <= 2;
    if (!isRegion && !isSection) topic = detected;
  }

  return {
    topic,
    section,
    region: region?.name ?? null,
    region_code: region?.code ?? null,
    region_terms: region === null ? [] : dedupeTerms(region.terms),
  };
}

function dedupeTerms(terms: readonly string[]): string[] {
  const seen = new Set<string>();
  const out: string[] = [];
  for (const term of terms) {
    const key = term.trim().toLowerCase();
    if (key === "" || seen.has(key)) continue;
    seen.add(key);
    out.push(key);
  }
  return out;
}

/** True when he narrowed the request at all, rather than asking for "the news". */
export function isScopedAsk(scope: NewsScope): boolean {
  return scope.topic !== null || scope.section !== null || scope.region !== null;
}

const SECTION_LABELS: Record<NewsSection, string> = {
  WORLD: "World",
  NATION: "National",
  BUSINESS: "Business",
  TECHNOLOGY: "Technology",
  ENTERTAINMENT: "Entertainment",
  SPORTS: "Sports",
  SCIENCE: "Science",
  HEALTH: "Health",
};

/**
 * What to print above the rundown, and what to hand the narration as "the
 * topic". Null for a bare ask, where "the news" needs no label.
 */
export function describeNewsScope(scope: NewsScope): string | null {
  const parts: string[] = [];
  if (scope.topic !== null) parts.push(scope.topic);
  else if (scope.section !== null) parts.push(SECTION_LABELS[scope.section]);
  if (scope.region !== null) {
    parts.push(parts.length === 0 ? scope.region : `in ${scope.region}`);
  }
  return parts.length === 0 ? null : parts.join(" ");
}

/**
 * A place the geocoder resolved, as far as scoping cares.
 *
 * Structurally typed rather than imported so this module stays free of the
 * ambient-HUD wire types — it is fed by `GeocodedPlace` today and could be fed
 * by anything with the same three fields tomorrow.
 */
export interface ScopedPlace {
  name: string;
  admin1?: string;
  country?: string;
  country_code?: string;
}

/**
 * Is this place inside the region the owner asked about?
 *
 * The whole of the Greece complaint, in one predicate. When he has asked for
 * the United States, a story that mentions Athens must not fly the camera to
 * Athens — not because the extraction was wrong (Athens really is in that
 * headline) but because it answers a question he did not ask.
 *
 * Compared on the geocoder's own fields rather than on headline text:
 * `country_code` is exact, where a string match on "United States" would fail
 * for every story that only names a state.
 *
 * Fails **open** on a missing country code. The alternative is discarding a
 * correct place over a field the geocoder happened not to send, and the cost
 * of that is the camera refusing to move for a story it placed perfectly well.
 */
export function placeIsInScope(
  place: ScopedPlace,
  scope: NewsScope | null,
): boolean {
  if (scope === null || scope.region === null) return true;
  if (scope.region_code !== null) {
    const code = place.country_code?.toUpperCase();
    return code === undefined || code === scope.region_code.toUpperCase();
  }
  // A subnational region: the state or city itself, or anything the geocoder
  // files under it.
  const wanted = scope.region.toLowerCase();
  return [place.name, place.admin1, place.country]
    .filter((part): part is string => Boolean(part))
    .some((part) => part.toLowerCase() === wanted);
}

/**
 * Which rolling channel suits the region he asked about.
 *
 * Deliberately coarse: the resolver's own ladder is better at "which of these
 * is actually up right now" than any table here would be, so this only nudges
 * it toward the right side of the world and hands everything else to
 * `"live news"`, which is the ladder's own entry point.
 */
export function liveChannelForScope(scope: NewsScope | null): string {
  const code = scope?.region_code?.toUpperCase() ?? null;
  if (code === "GB" || code === "IE") return "Sky News";
  if (code === "DE" || code === "AT" || code === "CH") return "DW News";
  if (
    code === "IL" || code === "IR" || code === "EG" || code === "SA"
    || code === "AE" || code === "IQ"
  ) {
    return "Al Jazeera";
  }
  return "live news";
}
