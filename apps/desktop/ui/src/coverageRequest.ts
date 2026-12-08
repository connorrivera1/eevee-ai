// "Now show me how the United States is responding."
//
// A request like that carries two things: somewhere to move the map to, and
// an *angle* — what about that place the owner wants to see. Handling only
// the place would put the map over Washington and then play the same clips
// about Tehran; handling only the angle would search the right thing and
// leave the map where it was.
//
// The important design choice here is that the angle is **the owner's own
// words**, not a category this module invented. Trying to classify a request
// as "reaction coverage" or "official response" would mean maintaining a
// taxonomy that is wrong the first time he phrases something new — and the
// search engine on the other end already understands English. So the job is
// only to strip the part of the sentence that addresses Eevee ("can you show
// me…") and hand the rest through, anchored to whatever topic is in play.
//
// Pure and deterministic, for the same reason as `storyLocation`: this
// decides what the map does and what plays on screen, and a second model call
// in that path is one more place to invent a place that then gets flown to.

import { locationCandidates } from "./storyLocation";

export interface CoverageRequest {
  /**
   * A place named in the request, if any. Null means "stay where you are and
   * change what is showing" — a perfectly ordinary request.
   */
  place: string | null;
  /**
   * What the owner actually wants to see, in his words, with the part
   * addressed to Eevee removed. Empty when the request was purely a move.
   */
  angle: string;
}

/**
 * Openers that address Eevee rather than describe the subject.
 *
 * Stripped so the residue is a search query rather than a command. Ordered
 * longest-first, and applied repeatedly, because these stack in real speech:
 * "okay now can you show me how…" is three of them.
 */
const ADDRESS_PREFIXES: RegExp[] = [
  /^(?:and\s+|also\s+|then\s+|now\s+|ok(?:ay)?\s+|so\s+|alright\s+|right\s+)+/i,
  /^(?:eevee|hey eevee)[,\s]+/i,
  /^(?:could|can|would|will)\s+you\s+(?:please\s+)?/i,
  /^(?:please\s+)?(?:show|pull\s+up|bring\s+up|give|get|find|put\s+up|open)\s+(?:me\s+)?/i,
  /^(?:take|bring)\s+me\s+(?:back\s+)?(?:to|over\s+to)\s+/i,
  /^(?:let'?s\s+)?(?:go|head|jump|switch|move|cut)\s+(?:back\s+)?(?:to|over\s+to)\s+/i,
  /^(?:what\s+about|how\s+about)\s+/i,
  /^(?:i\s+want\s+to\s+see|i'?d\s+like\s+to\s+see|i\s+wanna\s+see)\s+/i,
  /^(?:some|any|more|other)\s+/i,
];

/** Trailing politeness and punctuation that is not part of the request. */
const TRAILING_NOISE = /[\s,]*(?:please|thanks|thank\s+you)?[\s.?!,]*$/i;

/**
 * Words that make the sentence a *request for coverage* rather than a
 * question to be answered in speech.
 *
 * "How is the US responding" is a question Eevee should answer out loud.
 * "Show me how the US is responding" is a request for panels. The difference
 * is an explicit imperative, and it matters because getting it wrong either
 * floods the screen with panels for every question, or answers a request to
 * see something with a sentence.
 */
const COVERAGE_IMPERATIVES =
  /\b(?:show|pull\s+up|bring\s+up|put\s+up|open|find|get|give)\b|\b(?:take|bring)\s+me\b|\b(?:go|switch|cut|jump|head)\s+(?:back\s+)?to\b/i;

/** Nouns that mean "the visual coverage", not a subject to search for. */
const COVERAGE_NOUNS =
  /\b(?:clips?|videos?|footage|coverage|sources?|articles?|angles?|feeds?|streams?|reports?)\b/i;

/**
 * Does this utterance ask to be *shown* coverage, as opposed to asking a
 * question Eevee should answer in a sentence?
 *
 * Requires either an explicit imperative or an explicit coverage noun. Both
 * are deliberate: without the imperative every "how is X responding" would
 * throw panels at him instead of an answer, and without the noun a bare
 * "show me" that meant something else would too.
 */
export function isCoverageRequest(text: string): boolean {
  const trimmed = text.trim();
  if (trimmed === "") return false;
  return COVERAGE_IMPERATIVES.test(trimmed) || COVERAGE_NOUNS.test(trimmed);
}

/**
 * Split a coverage request into where to look and what to look for.
 *
 * The place is taken from the owner's own sentence using the same proper-noun
 * machinery that reads it out of a headline, so "take me back to the United
 * States" and a story that says "in the United States" resolve identically.
 */
export function parseCoverageRequest(text: string): CoverageRequest {
  let angle = text.trim();
  // Strip the addressing layer, repeatedly — these stack in real speech.
  for (let pass = 0; pass < 4; pass += 1) {
    const before = angle;
    for (const prefix of ADDRESS_PREFIXES) {
      angle = angle.replace(prefix, "");
    }
    angle = angle.trim();
    if (angle === before) break;
  }
  angle = angle.replace(TRAILING_NOISE, "").trim();

  // The place, if the request named one. `locationCandidates` is built for
  // headlines but the signals are the same — a proper noun after "to", "in"
  // or "from" is a place in a spoken request too.
  const candidates = locationCandidates(angle, "", 2);
  const place = candidates.length > 0 ? candidates[0].phrase : null;

  return { place, angle };
}

/**
 * The query to search for coverage with.
 *
 * Anchored to the topic in play so "how are they responding" does not become
 * a search for the words "how are they responding" — the subject is what
 * Eevee was already talking about, and the owner should not have to restate
 * it. Bounded because it reaches a subprocess argument.
 */
/**
 * Whether the sentence asks for the news itself, with no subject of its own.
 *
 * # Why this has to be decided before the coverage branch
 *
 * "Pull up the news" contains "pull up", which is a coverage imperative — so
 * `isCoverageRequest` claims it, the coverage branch runs a clip-and-map
 * search for the literal phrase "the news", and the rundown he actually asked
 * for never appears. The news ladder that would have raised it sits further
 * down the same chain and is never reached.
 *
 * The distinction is not the verb, it is whether anything is left once the
 * verb and the word "news" are removed. "Pull up the news" leaves nothing: he
 * wants the rundown. "Pull up the news on the Seattle shooting" leaves a
 * subject, and that is genuinely a coverage request.
 */
export function isBareNewsRequest(text: string): boolean {
  let residue = text.trim().toLowerCase();
  if (residue === "") return false;
  for (let pass = 0; pass < 4; pass += 1) {
    const before = residue;
    for (const prefix of ADDRESS_PREFIXES) residue = residue.replace(prefix, "");
    residue = residue.trim();
    if (residue === before) break;
  }
  // The words that name the rundown rather than a subject within it.
  const NEWS_WORDS =
    /\b(?:the\s+)?(?:news|headlines|rundown|briefing|top\s+stories|stories|current\s+events|what(?:'|\u2019)?s\s+(?:going\s+on|happening))\b/gi;
  if (!NEWS_WORDS.test(residue)) return false;
  residue = residue
    .replace(NEWS_WORDS, " ")
    .replace(TRAILING_NOISE, " ")
    // Possessives first, so "today's top stories" does not leave a stray "s"
    // behind and read as a subject. Both apostrophes, because a transcriber
    // writes U+2019 and a keyboard writes U+0027.
    .replace(/['\u2019]s\b/gi, " ")
    // Anything left that is only glue is not a subject.
    .replace(
      /\b(?:for|me|my|up|the|a|an|please|now|again|latest|some|of|on|about|and|today|tonight|this|morning|afternoon|evening|right|currently|world|s)\b/gi,
      " ",
    )
    .replace(/[^\p{L}\p{N}]+/gu, " ")
    .trim();
  return residue === "";
}

export function coverageQuery(
  topic: string | null,
  request: CoverageRequest,
): string {
  const parts = [topic ?? "", request.angle]
    .map((part) => part.trim())
    .filter((part) => part !== "");
  // Deduplicate: if the owner named the topic himself, saying it twice makes
  // a worse query, not a more specific one.
  const seen = new Set<string>();
  const words: string[] = [];
  for (const word of parts.join(" ").split(/\s+/)) {
    const key = word.toLowerCase().replace(/[^\p{L}\p{N}]/gu, "");
    if (key === "") continue;
    if (seen.has(key)) continue;
    seen.add(key);
    words.push(word);
  }
  return words.join(" ").slice(0, 160);
}


/**
 * Whether he is telling her to stop listening.
 *
 * # Why this lives in the instant ladder
 *
 * "Mute yourself" and "stop listening" were wired end to end and dead at both
 * ends: the only two commands that could emit the `mute_voice` payload sat
 * behind `submit_local_command`, which nothing calls, and the one listener for
 * `eevee://ui-action` dropped every payload that was not the voice-activation
 * event. So the vocabulary existed, was documented, and could not be reached
 * from either direction.
 *
 * Rebuilt here rather than through a tool because of what it is. "Stop
 * listening" must take effect NOW — routing it through a model round trip means
 * she keeps listening for the second and a half it takes her to decide to stop,
 * which is the whole thing he is objecting to when he says it.
 *
 * Deliberately narrow. "Stop" alone is not here: he says it to interrupt a
 * sentence, and barge-in already handles that. This is only the explicit
 * instruction to close the microphone.
 */
export function isStopListeningIntent(text: string): boolean {
  const cleaned = text
    .trim()
    .toLowerCase()
    .replace(/['’]/gu, "'")
    .replace(/[^\p{L}\p{N}\s']/gu, " ")
    .replace(/\s+/gu, " ")
    .trim();
  if (cleaned === "") return false;
  // Every alternative names the microphone or the act of listening. An earlier
  // draft had a bare `turn (?:off|...)`, which matched "turn off the lights" —
  // a sentence about his house that would have closed her microphone.
  return /^(?:(?:hey |ok |okay )?eevee[, ]+)?(?:please )?(?:(?:you can )?(?:mute|silence) (?:yourself|the mic(?:rophone)?)|(?:stop|quit) listening|(?:stop|close|mute) the mic(?:rophone)?|turn (?:off )?the mic(?:rophone)?(?: off)?)\b/u
    .test(cleaned);
}
