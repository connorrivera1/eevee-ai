// Where did this story happen?
//
// Answering that from a headline is the interesting half of "show me where
// this is". The approach here is deliberately NOT a curated gazetteer: a
// hand-maintained list of places is wrong the day a story breaks somewhere
// nobody thought to add, and news happens everywhere. Instead this module
// only *proposes* — it pulls the proper-noun phrases out of a story and ranks
// them by how much the sentence around them reads like a location — and the
// caller resolves them against the real geocoder, which is a gazetteer of the
// entire planet that nobody here has to maintain.
//
// The ranking matters because headlines are full of capitalised things that
// are not places. "Reuters reports Sarah Chen told Parliament that Bordeaux
// is burning" has five proper nouns and one location. The signals that
// separate them are cheap and surprisingly strong: a locative preposition in
// front ("in", "near", "off"), position in the title, and not being one of
// the small number of capitalised words that are never places.
//
// Everything here is pure and deterministic. No model call: a second
// inference pass is one more thing to hallucinate a place that then gets
// flown to confidently, which is the exact failure this must not have.

/** A proposed place, with why it was proposed. */
export interface LocationCandidate {
  /** The phrase to hand the geocoder. */
  phrase: string;
  /** Higher is a better bet. See `scoreCandidate`. */
  score: number;
}

/**
 * Capitalised words that disqualify a phrase wherever they appear in it.
 *
 * Newsrooms, institutions, honorifics and calendar words: none of these is
 * ever part of the *location* of a story, and several of them ARE real places
 * — Reuters is a surname, Congress is a town in Arizona — which is exactly
 * why they must be named rather than left to the geocoder, which would
 * happily resolve them and send the map to Arizona because a story mentioned
 * Congress.
 */
const NEVER_A_PLACE_WORD = new Set(
  [
    // Newsrooms and wires — always present, never the subject's location.
    "reuters", "ap", "bbc", "npr", "cnn", "fox", "sky", "jazeera",
    "bloomberg", "cnbc", "abc", "cbs", "nbc", "pbs", "afp", "dw", "guardian",
    "times", "post", "journal", "politico", "axios", "vox",
    // Institutions that resolve to real towns.
    "congress", "parliament", "senate", "pentagon", "kremlin", "cabinet",
    "commons", "lords", "nato", "opec", "nasa", "fbi", "cia", "nhs", "epa",
    "doj", "imf",
    // Titles and honorifics that lead a name.
    "president", "minister", "secretary", "chancellor", "governor", "mayor",
    "senator", "congressman", "congresswoman", "judge", "justice", "king",
    "queen", "prince", "princess", "pope", "dr", "mr", "mrs", "ms", "sir",
    "lord", "lady", "general", "admiral", "captain",
    // Calendar.
    "eevee", "tuesday", "wednesday", "thursday", "eevee", "saturday",
    "sunday", "january", "february", "march", "april", "june", "july",
    "august", "september", "october", "november", "december",
  ].map((word) => word.toLowerCase()),
);

/**
 * Phrases that are never a place *as a whole*, checked only against the
 * complete phrase.
 *
 * Separate from the word list on purpose. "New" belongs here and emphatically
 * not there: as a lone headline-opening word it is noise, but as a word
 * inside a phrase it opens New York, New Delhi, New Orleans, New Zealand and
 * New South Wales. A rule that rejected any phrase containing it would throw
 * away a large fraction of the places news actually happens in.
 */
const NEVER_A_PLACE_PHRASE = new Set(
  [
    "the", "a", "an", "this", "that", "these", "those", "it", "he", "she",
    "they", "we", "you", "i", "new", "breaking", "live", "update",
    "exclusive", "watch", "video", "opinion", "analysis", "report", "first",
    "last", "more", "after", "before", "how", "why", "what", "when", "where",
    "who", "may", "house", "white house", "downing street", "supreme court",
    "united nations", "european union", "world bank", "federal reserve",
    "associated press", "al jazeera", "sky news", "fox news", "bbc world",
    "the guardian", "the times", "new york times", "washington post",
    "wall street journal", "un", "eu", "who", "fed", "sec", "ice",
  ].map((word) => word.toLowerCase()),
);

/** Suffixes that make a capitalised phrase an organisation, not a place. */
const ORGANISATION_SUFFIXES = [
  "inc", "corp", "corporation", "ltd", "limited", "llc", "plc", "co",
  "company", "group", "holdings", "partners", "capital", "ventures", "bank",
  "university", "college", "school", "institute", "hospital", "airlines",
  "airways", "motors", "industries", "technologies", "systems", "labs",
  "party", "union", "association", "federation", "committee", "council",
  "commission", "agency", "authority", "department", "ministry", "office",
];

/**
 * Prepositions that put a place after them. This is the single strongest
 * signal available without understanding the sentence, and it is what lets
 * "evacuations near Bordeaux" beat "Bordeaux Wine Council" reliably.
 */
const LOCATIVE_PREPOSITIONS = new Set([
  "in", "at", "near", "outside", "inside", "off", "across", "from", "into",
  "toward", "towards", "around", "throughout", "along", "beyond", "over",
  "under", "through", "between", "west", "east", "north", "south",
]);

/**
 * Lowercase words allowed *inside* a multi-word place name.
 *
 * Deliberately excludes "on", "and" and "the", which are all real connectors
 * in some place names and far more often ordinary sentence glue. Allowing
 * "on" turned "landed in Kathmandu on Tuesday" into the single phrase
 * "Kathmandu on Tuesday"; allowing "and" would fuse "Bordeaux and Paris" into
 * one place that exists nowhere. Losing Stratford-upon-Avon's cousins is the
 * cheaper mistake, and punctuation already splits the common two-place case.
 */
const INTERNAL_CONNECTORS = new Set([
  "of", "de", "del", "della", "da", "do", "dos", "du", "la", "le", "les",
  "el", "al", "van", "von", "der", "den", "upon",
]);

interface RawSpan {
  phrase: string;
  precedingWord: string | null;
  /**
   * True when this span opens a sentence, where capitalisation is free and
   * therefore carries no evidence that the word is a proper noun at all.
   */
  sentenceInitial: boolean;
  /** Where the span starts, as a fraction of the text (0 = very front). */
  position: number;
  /** True when the span came from the headline rather than the summary. */
  fromTitle: boolean;
}

function isCapitalised(word: string): boolean {
  const first = word[0];
  return first !== undefined && first === first.toUpperCase()
    && first !== first.toLowerCase();
}

/**
 * Pull contiguous runs of capitalised words, allowing the small connectors
 * that appear inside real place names ("Isle of Man", "Rio de Janeiro").
 */
function properNounSpans(text: string, fromTitle: boolean): RawSpan[] {
  // Split on whitespace but keep punctuation attached so it can be trimmed
  // per-token; a comma is a span boundary, an apostrophe is not.
  const words = text.split(/\s+/).filter((word) => word !== "");
  const spans: RawSpan[] = [];
  let index = 0;

  while (index < words.length) {
    const bare = words[index].replace(/^[^\p{L}\p{N}]+/u, "");
    if (bare === "" || !isCapitalised(bare)) {
      index += 1;
      continue;
    }
    const start = index;
    const parts: string[] = [];
    let cursor = index;
    let endedOnPunctuation = false;

    while (cursor < words.length) {
      const token = words[cursor];
      const clean = token.replace(/^[^\p{L}\p{N}]+/u, "").replace(/[^\p{L}\p{N}.'’-]+$/u, "");
      if (clean === "") break;
      const lower = clean.toLowerCase();
      const capitalised = isCapitalised(clean);
      const connector = INTERNAL_CONNECTORS.has(lower);
      // A connector may sit inside a span but never start or end it.
      if (!capitalised && !(connector && parts.length > 0)) break;
      parts.push(clean);
      // Punctuation after this token closes the span: "Bordeaux, France" is
      // two candidates, not one phrase, and "Bordeaux." ends the sentence.
      endedOnPunctuation = /[,;:.!?—–]$/.test(token);
      cursor += 1;
      if (endedOnPunctuation) break;
    }

    // Trim trailing connectors ("Bank of" is not a phrase).
    while (parts.length > 0 && INTERNAL_CONNECTORS.has(parts[parts.length - 1].toLowerCase())) {
      parts.pop();
    }

    if (parts.length > 0) {
      const previous = start > 0 ? words[start - 1] : null;
      spans.push({
        phrase: parts.join(" ").replace(/[.]$/, ""),
        precedingWord: previous === null
          ? null
          : previous.replace(/[^\p{L}]/gu, "").toLowerCase(),
        sentenceInitial: previous === null || /[.!?:]$/.test(previous),
        position: words.length === 0 ? 0 : start / words.length,
        fromTitle,
      });
    }
    index = Math.max(cursor, start + 1);
  }
  return spans;
}

/**
 * Countries, as a headline is likely to name one.
 *
 * The one corroborator a sentence-opening word can have that costs nothing to
 * check and cannot be faked by an ordinary noun. The rule below exists because
 * "Rescue teams reach the last village" would otherwise fly the map to Rescue,
 * California — and no word list could enumerate every ordinary word that opens
 * a sentence. But the *inverse* list is small, closed, and changes about once a
 * decade, so it can be enumerated exactly.
 *
 * Measured against the owner's own feed, this is not a marginal case: of four
 * real headlines, two named their country as the first word and resolved to
 * nothing ("Ghana mourns its tallest man", "Burma approves death penalty..."),
 * which is why his globe never flew for them.
 *
 * Alternates and short forms are included because newsrooms use them: Burma for
 * Myanmar, UK, US, UAE.
 */
const COUNTRY_NAMES = new Set([
  "afghanistan", "albania", "algeria", "andorra", "angola", "argentina", "armenia",
  "australia", "austria", "azerbaijan", "bahamas", "bahrain", "bangladesh", "barbados",
  "belarus", "belgium", "belize", "benin", "bhutan", "bolivia", "bosnia", "botswana",
  "brazil", "brunei", "bulgaria", "burkina faso", "burma", "burundi", "cambodia",
  "cameroon", "canada", "chad", "chile", "china", "colombia", "congo", "croatia",
  "cuba", "cyprus", "czechia", "denmark", "djibouti", "dominica", "ecuador", "egypt",
  "england", "eritrea", "estonia", "eswatini", "ethiopia", "fiji", "finland", "france",
  "gabon", "gambia", "georgia", "germany", "ghana", "greece", "grenada", "guatemala",
  "guinea", "guyana", "haiti", "honduras", "hungary", "iceland", "india", "indonesia",
  "iran", "iraq", "ireland", "israel", "italy", "jamaica", "japan", "jordan",
  "kazakhstan", "kenya", "kiribati", "kosovo", "kuwait", "kyrgyzstan", "laos",
  "latvia", "lebanon", "lesotho", "liberia", "libya", "liechtenstein", "lithuania",
  "luxembourg", "madagascar", "malawi", "malaysia", "maldives", "mali", "malta",
  "mauritania", "mauritius", "mexico", "moldova", "monaco", "mongolia", "montenegro",
  "morocco", "mozambique", "myanmar", "namibia", "nauru", "nepal", "netherlands",
  "new zealand", "nicaragua", "niger", "nigeria", "norway", "oman", "pakistan",
  "palau", "palestine", "panama", "paraguay", "peru", "philippines", "poland",
  "portugal", "qatar", "romania", "russia", "rwanda", "samoa", "scotland", "senegal",
  "serbia", "seychelles", "singapore", "slovakia", "slovenia", "somalia",
  "south africa", "south korea", "north korea", "south sudan", "spain", "sri lanka",
  "sudan", "suriname", "sweden", "switzerland", "syria", "taiwan", "tajikistan",
  "tanzania", "thailand", "togo", "tonga", "tunisia", "turkey", "turkmenistan",
  "tuvalu", "uae", "uganda", "ukraine", "united arab emirates", "united kingdom",
  "united states", "uruguay", "us", "usa", "uk", "uzbekistan", "vanuatu", "venezuela",
  "vietnam", "wales", "yemen", "zambia", "zimbabwe",
]);

/** True when a phrase is a country, so it may open a sentence and still count. */
export function isCountryName(phrase: string): boolean {
  return COUNTRY_NAMES.has(phrase.trim().toLowerCase().replace(/[.'’]+$/u, ""));
}

function isDisqualified(phrase: string): boolean {
  // Possessives are stripped for the *check* only, never from the phrase the
  // geocoder eventually sees. "FBI's" is the same newsroom as "FBI" and has to
  // be blocked identically — it was not, so "Burma approves death penalty for
  // scammers after FBI's $8 billion crackdown" offered the map "FBI's" as its
  // best location and Burma only as a runner-up.
  const lower = phrase.toLowerCase().replace(/['’]s\b/gu, "");
  if (NEVER_A_PLACE_PHRASE.has(lower)) return true;
  const words = lower.split(" ");
  // Any word being a newsroom, institution or title kills the phrase:
  // "President Macron" and "BBC Verify" are not places.
  if (words.some((word) => NEVER_A_PLACE_WORD.has(word))) return true;
  const last = words[words.length - 1].replace(/[^\p{L}]/gu, "");
  if (ORGANISATION_SUFFIXES.includes(last)) return true;
  // All-caps runs are acronyms (NATO, GDP), not place names as written.
  if (phrase === phrase.toUpperCase() && phrase.replace(/[^\p{L}]/gu, "").length > 1) {
    return true;
  }
  return false;
}

/**
 * How good a bet is this span?
 *
 * The weights are ordinal, not calibrated — what matters is the ordering they
 * produce, because the caller tries candidates against the geocoder in order
 * and stops at the first that resolves. A wrong candidate that fails to
 * geocode costs one request; a wrong candidate that *does* geocode is the
 * failure mode worth spending signal on.
 */
function scoreCandidate(span: RawSpan): number {
  let score = 1;
  // The strongest signal by far: something sits after "in", "near", "off".
  if (span.precedingWord !== null && LOCATIVE_PREPOSITIONS.has(span.precedingWord)) {
    score += 6;
  }
  // Headlines put the place late ("… evacuations near Bordeaux"); the
  // sentence subject at position 0 is usually a person or an organisation.
  if (span.fromTitle) score += 2;
  if (span.position > 0.4) score += 1;
  // Multi-word proper nouns are more often places than people are, and a
  // person's full name is usually two words, so this is weak on its own.
  if (span.phrase.includes(" ")) score += 1;
  return score;
}

/**
 * Ordered guesses at where a story happened, best first.
 *
 * Returns an empty list rather than a weak guess when nothing in the text
 * reads like a location. The caller must treat empty as "say you don't know"
 * — a map confidently centred on the wrong continent is worse than no map,
 * because the owner has no way to tell it is wrong.
 */
export function locationCandidates(
  title: string,
  summary = "",
  limit = 4,
): LocationCandidate[] {
  const raw = [
    ...properNounSpans(title, true),
    ...properNounSpans(summary, false),
  ].filter((span) => !isDisqualified(span.phrase));

  // These feeds write sentence-case headlines, which makes mid-sentence
  // capitalisation real evidence of a proper noun and the first word of a
  // sentence no evidence at all. "Inflation slows for a third month" and
  // "Rescue teams reach the last village" open with ordinary words that no
  // word list could enumerate, and both would otherwise be handed to a
  // geocoder that will find *something* — there is a Rescue in California.
  //
  // So a sentence-opening span needs corroboration, and there are three things
  // that can supply it: it is a multi-word run (ordinary sentences do not open
  // with two capitalised words in a row), the same phrase appears again
  // somewhere that is not a sentence start, or **it is the name of a country**.
  //
  // That third one was missing, and the cost was not the marginal one this
  // comment used to predict. Measured against the owner's own feed, half of
  // his headlines led with their country and resolved to nothing:
  //
  //     "Ghana mourns its tallest man"                          -> (nothing)
  //     "Burma approves death penalty for scammers ..."         -> (nothing)
  //
  // His globe never flew, and the reason was here rather than in any of the
  // choreography. A closed list of ~190 country names cannot resurrect
  // "Inflation" or "Rescue" — the two cases this rule was written to stop —
  // so it buys the common case back at no cost to the safety property.
  //
  // The residual cost is still real and still accepted: a headline whose only
  // mention of its location is a first word that is a *city* — "Bordeaux burns
  // as crews retreat" — yields nothing, and Eevee says she cannot tell where.
  // That is the right side to err on. Saying "I can't place that one" is
  // recoverable; flying the map to California and narrating it as the site of
  // a French wildfire is not, because the owner has no way to catch it.
  const corroborated = new Set(
    raw
      .filter((span) => !span.sentenceInitial)
      .map((span) => span.phrase.toLowerCase()),
  );
  const spans = raw.filter(
    (span) => !span.sentenceInitial
      || span.phrase.includes(" ")
      || isCountryName(span.phrase)
      || corroborated.has(span.phrase.toLowerCase()),
  );

  // Merge duplicates, keeping the best score each phrase ever earned: a place
  // named once after "in" and once at the front of a sentence is still a
  // place named after "in".
  const best = new Map<string, LocationCandidate>();
  for (const span of spans) {
    const key = span.phrase.toLowerCase();
    const score = scoreCandidate(span);
    const existing = best.get(key);
    if (existing === undefined) {
      best.set(key, { phrase: span.phrase, score });
    } else if (score > existing.score) {
      best.set(key, { phrase: existing.phrase, score });
    } else {
      // Repetition is itself mild evidence.
      best.set(key, { phrase: existing.phrase, score: existing.score + 0.5 });
    }
  }

  return [...best.values()]
    .sort((left, right) => right.score - left.score
      || left.phrase.localeCompare(right.phrase))
    .slice(0, limit);
}

/**
 * Does a geocoder result actually correspond to the phrase that was asked
 * for, or did the geocoder simply find the nearest thing it could?
 *
 * Open-Meteo answers almost anything with *something*, so this check is what
 * keeps a person's surname from becoming a village. Requiring the returned
 * name to match the phrase is strict on purpose: the cost of rejecting a real
 * match is one unanswered question, and the cost of accepting a wrong one is
 * Eevee stating a false fact about where an event happened.
 */
export function isConfidentMatch(phrase: string, resolvedName: string): boolean {
  const normalise = (value: string) =>
    value.toLowerCase().normalize("NFD").replace(/\p{Diacritic}/gu, "").trim();
  const asked = normalise(phrase);
  const got = normalise(resolvedName);
  if (asked === got) return true;
  // "Bordeaux" asked, "Bordeaux" inside "Greater Bordeaux" returned — accept
  // only on a whole-word boundary so "Ken" does not match "Kent".
  const boundary = new RegExp(`(^|\\s)${got.replace(/[.*+?^${}()|[\]\\]/gu, "\\$&")}($|\\s)`, "u");
  return boundary.test(asked);
}


/**
 * How close to sit over a resolved place.
 *
 * A pinned map is answering "where", and "where" means different distances
 * for different answers: for a country the answer is the country, and for a
 * shooting on a particular street the answer is that neighbourhood. One fixed
 * altitude gets one of those wrong — a continent-wide view of a street
 * incident tells the owner nothing, and a street-level view of "the United
 * States is responding" is absurd.
 *
 * Note this is for a *pinned panel*, not the map surface. The surface keeps
 * its regional resting altitude, which is the reel parity the owner asked
 * for (`HUD-STATE.md` H-D23); a widget is a detail view and is free to be
 * closer.
 *
 * Population is the signal because it is what the geocoder actually returns
 * and it tracks the size of the thing named far better than any name-based
 * guess would: Open-Meteo reports a country's whole population, a city's
 * city population, and a village's few thousand.
 */
export function zoomForPlace(place: {
  population?: number;
  admin1?: string;
  country?: string;
}): number {
  const population = place.population ?? 0;
  // No admin1 and a national-scale population: this is a country.
  if (place.admin1 === undefined && population > 3_000_000) return 4.4;
  if (population > 3_000_000) return 8.6;
  if (population > 500_000) return 9.8;
  if (population > 100_000) return 10.8;
  if (population > 20_000) return 11.6;
  // Small or unpopulated — a neighbourhood, a district, a named feature.
  // This is the "streets and the approximate area" end of the range.
  return 12.4;
}

/**
 * Pick the place a person would have meant, out of everything the geocoder
 * returned for one phrase.
 *
 * The caller used to take `places[0]` — whatever the geocoder happened to
 * rank first — and that is how a story about Trump National Golf Club in Los
 * Angeles County put the camera down in **California, Missouri**, a village
 * of about four thousand people. The name check could not catch it, because
 * "California" genuinely does match "California"; the geocoder simply
 * offered the wrong one first, and every downstream check agreed with it.
 *
 * Prominence is the tiebreak that fixes the whole class: asked for
 * "California" a reader means the state, not the village, and the same
 * reasoning settles Paris, London, Springfield and every other collision a
 * gazetteer carries. Population is the figure already on the wire for it.
 *
 * The geocoder's own ordering is kept as the tiebreak, so a set with no
 * population data behaves exactly as before rather than being reshuffled by
 * a comparison of two undefineds — which is why this is a linear scan with a
 * strict `>` rather than a sort.
 */
/*
 * Constrained to `object`, not to `{ population?: number }`, and the field is
 * read through a cast. TypeScript's weak-type check rejects an argument whose
 * properties do not overlap an all-optional constraint — so the narrower
 * signature refuses the very case this function exists for: a gazetteer entry
 * that carries no population at all.
 */
export function mostProminentPlace<T extends object>(
  places: readonly T[],
): T | null {
  let best: T | null = null;
  let bestPopulation = -1;
  for (const place of places) {
    const value = (place as { population?: number }).population;
    const population = typeof value === "number" ? value : 0;
    if (best === null || population > bestPopulation) {
      best = place;
      bestPopulation = population;
    }
  }
  return best;
}
