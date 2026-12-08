import { describe, expect, it, vi } from "vitest";
import { RealtimeSpeechQueue } from "./realtimeSpeech";

/**
 * A queue whose restyle can be given a per-phrase cost.
 *
 * The cost is a function of the phrase, not a constant, because a constant
 * proves nothing about ordering: three restyles that take the same time finish
 * in order whether or not the queue serialises them.
 */
function queue(overrides: Partial<{ refineDelay: (phrase: string) => number }> = {}) {
  const spoken: string[] = [];
  const refined: { phrase: string; opening: boolean }[] = [];
  const stop = vi.fn();
  const q = new RealtimeSpeechQueue({
    refine: async (phrase, opening) => {
      refined.push({ phrase, opening });
      const delay = overrides.refineDelay?.(phrase) ?? 0;
      if (delay) {
        await new Promise((resolve) => setTimeout(resolve, delay));
      }
      // Stands in for the LoRA: same facts, terser.
      return phrase.replace(/^It appears that /u, "");
    },
    speak: (phrase) => {
      spoken.push(phrase);
    },
    stop,
  });
  return { q, spoken, refined, stop };
}

/**
 * A promise this file resolves by hand.
 *
 * Lets a test decide when a restyle lands instead of waiting out a duration and
 * hoping. Every wait here is on the queue's own work — `q.idle()` — or on one of
 * these; none is on a clock, because the number of turns a phrase needs scales
 * with how many are ahead of it, and a machine under load takes longer than any
 * number we would have picked.
 */
function deferred() {
  let resolve!: () => void;
  const promise = new Promise<void>((settle) => {
    resolve = settle;
  });
  return { promise, resolve };
}

describe("RealtimeSpeechQueue", () => {
  it("speaks a finished thought before the reply is over", async () => {
    // The property the old path had and must not lose: she starts talking once
    // she has finished a thought, not once she has finished the answer.
    const { q, spoken } = queue();
    q.push("Six workers are live. ");
    await q.idle();
    expect(spoken).toEqual(["Six workers are live."]);
  });

  it("marks only the first phrase as the opening", async () => {
    // The opening gets a tighter restyle budget downstream, because nothing is
    // playing yet and its latency is silence he waits through.
    const { q, refined } = queue();
    q.push("Six workers are live. ");
    q.push("Rankforge is on step three. ");
    await q.idle();
    expect(refined.map((entry) => entry.opening)).toEqual([true, false]);
  });

  it("passes each phrase through the restyle before speaking it", async () => {
    const { q, spoken } = queue();
    q.push("It appears that the build passed. ");
    await q.idle();
    expect(spoken).toEqual(["the build passed."]);
  });

  it("speaks an unfinished thought when the turn ends", async () => {
    // A trailing clause with no terminator would otherwise be swallowed.
    const { q, spoken } = queue();
    q.push("Rankforge is on step three");
    q.finish();
    await q.idle();
    expect(spoken).toEqual(["Rankforge is on step three"]);
  });

  it("keeps phrases in the order they were written", async () => {
    // Descending restyle costs, so a queue that ran the phrases concurrently
    // would finish them backwards rather than pass by luck.
    const cost = new Map([
      ["First thing.", 15],
      ["Second thing.", 10],
      ["Third thing.", 5],
    ]);
    const { q, spoken } = queue({ refineDelay: (phrase) => cost.get(phrase) ?? 0 });
    q.push("First thing. Second thing. Third thing. ");
    await q.idle();
    expect(spoken).toEqual(["First thing.", "Second thing.", "Third thing."]);
  });

  it("stops speaking the moment he interrupts", () => {
    const { q, stop } = queue();
    q.push("Six workers are live. ");
    q.interrupt();
    expect(stop).toHaveBeenCalled();
  });

  it("never speaks a phrase whose restyle finished after the interruption", async () => {
    // The race that matters: he cuts her off while a restyle is in flight, and
    // the result lands afterwards. Speaking it would be Eevee answering a
    // question he has already moved on from.
    //
    // Both halves of that are made to happen rather than waited for: the test
    // does not interrupt until the restyle has actually been entered, and the
    // restyle does not land until after the interruption.
    const spoken: string[] = [];
    const entered = deferred();
    const lands = deferred();
    const q = new RealtimeSpeechQueue({
      refine: async (phrase) => {
        entered.resolve();
        await lands.promise;
        return phrase;
      },
      speak: (phrase) => {
        spoken.push(phrase);
      },
      stop: () => undefined,
    });
    q.push("Six workers are live. ");
    await entered.promise;
    // Taken before the interruption, which resets the queue's own chain: this is
    // the handle on the abandoned work, and the only way to wait for the moment
    // it decides not to speak.
    const abandoned = q.idle();
    q.interrupt();
    lands.resolve();
    await abandoned;
    expect(spoken).toEqual([]);
  });

  it("drops a half-written sentence on interruption", async () => {
    // Otherwise the fragment would be spoken later, out of context.
    const { q, spoken } = queue();
    q.push("Six workers are");
    q.interrupt();
    q.finish();
    await q.idle();
    expect(spoken).toEqual([]);
  });

  it("treats the first phrase after an interruption as a new opening", async () => {
    const { q, refined } = queue();
    q.push("Six workers are live. ");
    await q.idle();
    q.interrupt();
    q.push("Actually, four. ");
    await q.idle();
    expect(refined.at(-1)?.opening).toBe(true);
  });

  it("survives a restyle that throws", async () => {
    // A failed restyle must not take the conversation down; the phrase is
    // dropped and the next one still speaks.
    const spoken: string[] = [];
    let first = true;
    const q = new RealtimeSpeechQueue({
      refine: async (phrase) => {
        if (first) {
          first = false;
          throw new Error("speaker offline");
        }
        return phrase;
      },
      speak: (phrase) => {
        spoken.push(phrase);
      },
      stop: () => undefined,
    });
    q.push("One. ");
    await q.idle();
    q.push("Two. ");
    await q.idle();
    expect(spoken).toEqual(["Two."]);
  });

  it("says nothing for an empty turn", async () => {
    const { q, spoken } = queue();
    q.finish();
    await q.idle();
    expect(spoken).toEqual([]);
  });
});
