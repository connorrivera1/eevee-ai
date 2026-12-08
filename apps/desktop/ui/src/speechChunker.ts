/**
 * Cuts a reply into speakable phrases while it is still being written.
 *
 * Eevee should start talking as soon as it has finished a thought, not once it
 * has finished the whole answer. A phrase is released only when the text proves
 * it is complete — a terminator followed by whitespace — so the synthesiser is
 * never handed half a word.
 */

/** Longest run without a terminator before it is spoken anyway. */
export const MAX_PHRASE_CHARS = 220;
/** Shortest phrase worth sending on its own. */
const MIN_PHRASE_CHARS = 2;

const TERMINATORS = new Set([".", "!", "?", "…", ";", ":"]);

/**
 * Boundaries that only count while nothing has been spoken yet.
 *
 * The gap the owner actually perceives is the one before Eevee's *first*
 * word — after that, audio is playing and the synthesiser is a phrase ahead of
 * him, so the rest of the reply can wait for whole sentences and keep its
 * prosody. Only the opening is worth cutting early.
 */
const SOFT_BOUNDARIES = new Set([",", "—", "–"]);

/**
 * Longest opening run before it is cut at a word boundary anyway.
 *
 * Much shorter than {@link MAX_PHRASE_CHARS}: a reply that opens with a long
 * clause and no comma would otherwise hold her silent for the whole of it.
 */
const FIRST_PHRASE_MAX_CHARS = 70;

/**
 * Shortest opening fragment worth speaking on its own.
 *
 * Below this a soft boundary produces something clipped ("Right," on its own),
 * which buys a few tens of milliseconds at the cost of sounding broken. Whole
 * words, not syllables.
 */
const FIRST_PHRASE_MIN_CHARS = 12;

export interface PhraseSplit {
  /** Phrases that are complete and can be spoken now. */
  phrases: string[];
  /** Text still being written, to be carried into the next delta. */
  rest: string;
}

function isWhitespace(character: string | undefined): boolean {
  return character !== undefined && /\s/.test(character);
}

/**
 * Splits the pending buffer at finished phrases.
 *
 * A terminator only counts when whitespace follows it, so `3.5` and `eevee.ai`
 * stay whole. Text after the last boundary is returned as `rest` rather than
 * guessed at.
 */
export function splitSpokenPhrases(buffer: string, opening = false): PhraseSplit {
  const phrases: string[] = [];
  let start = 0;
  // Tracks the opening across this call *and* the caller's stream: `opening`
  // says nothing has been spoken yet, and this goes false the moment the first
  // phrase is released, so the eager rules never apply twice.
  let atOpening = opening;

  for (let index = 0; index < buffer.length; index += 1) {
    const character = buffer[index];
    const next = buffer[index + 1];
    const atNewline = character === "\n";
    const atTerminator = TERMINATORS.has(character) && isWhitespace(next);
    const atSoftBoundary = atOpening
      && SOFT_BOUNDARIES.has(character)
      && isWhitespace(next);
    if (!atNewline && !atTerminator && !atSoftBoundary) continue;

    const end = atNewline ? index : index + 1;
    const phrase = buffer.slice(start, end).trim();
    // A soft boundary has to clear a higher bar than a real terminator: it is a
    // guess about where a thought pauses, and a wrong guess is audible.
    const floor = atSoftBoundary ? FIRST_PHRASE_MIN_CHARS : MIN_PHRASE_CHARS;
    if (phrase.length >= floor) {
      phrases.push(phrase);
      start = end;
      atOpening = false;
    }
  }

  let rest = buffer.slice(start);

  // A run-on with no punctuation still has to be spoken, so break it at the
  // last word boundary rather than letting the buffer grow without limit. The
  // opening gets a much shorter leash — see FIRST_PHRASE_MAX_CHARS.
  let limit = atOpening ? FIRST_PHRASE_MAX_CHARS : MAX_PHRASE_CHARS;
  while (rest.trim().length > limit) {
    const window = rest.slice(0, limit);
    const boundary = window.lastIndexOf(" ");
    if (boundary <= 0) break;
    const phrase = rest.slice(0, boundary).trim();
    if (phrase.length < MIN_PHRASE_CHARS) break;
    phrases.push(phrase);
    rest = rest.slice(boundary);
    atOpening = false;
    limit = MAX_PHRASE_CHARS;
  }

  return { phrases, rest };
}
