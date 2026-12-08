import { describe, expect, it } from "vitest";
import { wakeWordHeardIn } from "./wakeConfirmation";

describe("wakeWordHeardIn", () => {
  it("accepts the phrase however it is punctuated", () => {
    expect(wakeWordHeardIn("Hey Eevee, what's the weather")).toBe(true);
    expect(wakeWordHeardIn("hey, Eevee!")).toBe(true);
    expect(wakeWordHeardIn("Eevee")).toBe(true);
  });

  it("accepts a transcriber that heard the name imperfectly", () => {
    // The question here is only whether the sound was her name at all.
    // Whether he ADDRESSED her is `classify_wake_intent`'s job.
    expect(wakeWordHeardIn("hey Frida")).toBe(true);
    expect(wakeWordHeardIn("Eevee's")).toBe(true);
  });

  it("rejects the measured false-accept class", () => {
    // Every one of these clears the shipped 0.66 detector threshold — see the
    // score table in `wakeConfirmation.ts`.
    for (const heard of [
      "they tried it",
      "they fried it",
      "they drive it",
      "he tried it",
      "they tied it",
    ]) {
      expect(wakeWordHeardIn(heard)).toBe(false);
    }
  });

  it("does not reject a phrase that really does contain her name", () => {
    // "stay Eevee", "say Eevee" and "make Eevee" also trip the detector, and
    // this check cannot tell them from the real thing — they contain the word.
    // That is correct: separating those is the intent gate's job, not this
    // one's, and pretending otherwise would be a second guesser.
    for (const heard of ["stay Eevee", "say Eevee", "make Eevee"]) {
      expect(wakeWordHeardIn(heard)).toBe(true);
    }
  });

  it("treats silence as no evidence rather than as evidence of a false wake", () => {
    // The pre-roll may not have reached the transcriber, or he may simply not
    // have spoken yet. Reading "no evidence" as "false accept" is how a gate
    // becomes a mute button.
    expect(wakeWordHeardIn("")).toBe(true);
    expect(wakeWordHeardIn("   ")).toBe(true);
    expect(wakeWordHeardIn("...")).toBe(true);
  });
});
