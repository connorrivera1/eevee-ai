import { describe, expect, it } from "vitest";
import { MAX_PHRASE_CHARS, splitSpokenPhrases } from "./speechChunker";

/** Feeds a reply in token-sized pieces, the way a delta stream arrives. */
function stream(tokens: readonly string[]): { spoken: string[]; rest: string } {
  let buffer = "";
  const spoken: string[] = [];
  for (const token of tokens) {
    buffer += token;
    const split = splitSpokenPhrases(buffer);
    spoken.push(...split.phrases);
    buffer = split.rest;
  }
  return { spoken, rest: buffer.trim() };
}

describe("splitSpokenPhrases", () => {
  it("holds text that has not finished a thought", () => {
    expect(splitSpokenPhrases("Eevee is still writ")).toEqual({
      phrases: [],
      rest: "Eevee is still writ",
    });
  });

  it("releases a sentence as soon as it is provably complete", () => {
    const split = splitSpokenPhrases("Two workers are live. Rankforge is on ");

    expect(split.phrases).toEqual(["Two workers are live."]);
    expect(split.rest.trim()).toBe("Rankforge is on");
  });

  it("waits for the whitespace that proves a terminator ended the sentence", () => {
    // Nothing yet: the full stop could still be an abbreviation or a decimal.
    expect(splitSpokenPhrases("It costs 3.").phrases).toEqual([]);
    expect(splitSpokenPhrases("It costs 3.5 today").phrases).toEqual([]);
    expect(splitSpokenPhrases("It costs 3.5 today. ").phrases).toEqual([
      "It costs 3.5 today.",
    ]);
  });

  it("keeps a domain and a decimal whole", () => {
    const { spoken, rest } = stream([
      "Deployed to ",
      "trykaira.ai",
      " at 99.9",
      "% uptime. ",
    ]);

    expect(spoken).toEqual(["Deployed to trykaira.ai at 99.9% uptime."]);
    expect(rest).toBe("");
  });

  it("reassembles exactly what was written, in order", () => {
    const tokens = [
      "Six workers",
      " are live.",
      " Rankforge",
      " is on step three",
      " of four!",
      " One publish",
      " is waiting on you?",
      " Yes",
    ];
    const { spoken, rest } = stream(tokens);

    expect(spoken).toEqual([
      "Six workers are live.",
      "Rankforge is on step three of four!",
      "One publish is waiting on you?",
    ]);
    expect(rest).toBe("Yes");
    expect([...spoken, rest].join(" ")).toBe(tokens.join("").trim());
  });

  it("breaks a line at a newline even without punctuation", () => {
    const split = splitSpokenPhrases("First line\nSecond line");

    expect(split.phrases).toEqual(["First line"]);
    expect(split.rest.trim()).toBe("Second line");
  });

  it("speaks a run-on before the buffer grows without limit", () => {
    const runOn = `${"word ".repeat(120)}`;
    const split = splitSpokenPhrases(runOn);

    expect(split.phrases.length).toBeGreaterThan(0);
    for (const phrase of split.phrases) {
      expect(phrase.length).toBeLessThanOrEqual(MAX_PHRASE_CHARS);
    }
    expect(split.rest.trim().length).toBeLessThanOrEqual(MAX_PHRASE_CHARS);
    expect([...split.phrases, split.rest].join(" ").split(/\s+/u).filter(Boolean))
      .toHaveLength(120);
  });

  it("never emits an empty or whitespace-only phrase", () => {
    for (const buffer of ["", "   ", ".", ". ", "\n\n\n", ". . . "]) {
      for (const phrase of splitSpokenPhrases(buffer).phrases) {
        expect(phrase.trim(), buffer).not.toBe("");
      }
    }
  });
});

/**
 * The opening is the only part of a reply whose delay the owner can feel. Once
 * audio is playing the synthesiser stays a phrase ahead of him, so these rules
 * exist to get the first word out and then get out of the way.
 */
describe("splitSpokenPhrases opening", () => {
  /** As above, but the caller reports that nothing has been spoken yet. */
  function streamOpening(tokens: readonly string[]): { spoken: string[]; rest: string } {
    let buffer = "";
    const spoken: string[] = [];
    for (const token of tokens) {
      buffer += token;
      const split = splitSpokenPhrases(buffer, spoken.length === 0);
      spoken.push(...split.phrases);
      buffer = split.rest;
    }
    return { spoken, rest: buffer.trim() };
  }

  it("starts speaking at the first comma instead of waiting for the sentence", () => {
    const buffer = "Checked the calendar, you have the Peterson call at two.";
    expect(splitSpokenPhrases(buffer, true).phrases[0])
      .toBe("Checked the calendar,");
  });

  it("leaves the same text whole when the opening is already past", () => {
    const buffer = "Checked the calendar, you have the Peterson call at two. ";
    expect(splitSpokenPhrases(buffer, false).phrases)
      .toEqual(["Checked the calendar, you have the Peterson call at two."]);
  });

  it("applies the eager rules to the opening only", () => {
    const { spoken, rest } = streamOpening([
      "Right, ",
      "the call moved to three. ",
      "Traffic is clear, ",
      "so you have time. ",
    ]);
    // "Right," is under the floor, so the opening runs to the first terminator.
    // The later comma is not a boundary — by then she is already talking.
    expect(spoken).toEqual([
      "Right, the call moved to three.",
      "Traffic is clear, so you have time.",
    ]);
    expect(rest).toBe("");
  });

  it("does not cut an opening fragment too short to stand alone", () => {
    // "Well," would be clipped; hold it and let the sentence carry it.
    expect(splitSpokenPhrases("Well, that is done. ", true).phrases)
      .toEqual(["Well, that is done."]);
  });

  it("cuts an unpunctuated opening far sooner than a mid-reply run-on", () => {
    const runOn = "word ".repeat(120);
    const opening = splitSpokenPhrases(runOn, true).phrases[0] ?? "";
    const middle = splitSpokenPhrases(runOn, false).phrases[0] ?? "";
    expect(opening.length).toBeLessThan(middle.length);
    expect(opening.length).toBeLessThanOrEqual(70);
  });

  it("loses no words when the opening is cut early", () => {
    const { spoken, rest } = streamOpening([
      "Fifty-one degrees out, ",
      "take the grey jacket. ",
      "Rain after six.",
    ]);
    expect([...spoken, rest].join(" ").trim())
      .toBe("Fifty-one degrees out, take the grey jacket. Rain after six.");
  });

  it("still refuses to split a decimal or a domain in the opening", () => {
    expect(splitSpokenPhrases("It is 3.5 miles out", true).phrases).toEqual([]);
    expect(splitSpokenPhrases("Try eevee.ai first", true).phrases).toEqual([]);
  });
});
