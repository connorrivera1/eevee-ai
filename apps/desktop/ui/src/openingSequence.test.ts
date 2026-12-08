import { describe, expect, it } from "vitest";
import { buildOpening, timeOfDay } from "./openingSequence";
import type { OpeningFacts } from "./openingSequence";

function facts(overrides: Partial<OpeningFacts> = {}): OpeningFacts {
  return {
    address: "Boss",
    hour: 8,
    monitors: [],
    pressing: [],
    ...overrides,
  };
}

const parts = (given: OpeningFacts) =>
  buildOpening(given).map((beat) => beat.openingReceiptPart);

/** The order he dictated, by sort key rather than by push order. */
const spokenOrder = (given: OpeningFacts) =>
  [...buildOpening(given)]
    .sort((left, right) => (left.sequence ?? 0) - (right.sequence ?? 0))
    .map((beat) => beat.openingReceiptPart);

describe("the opening", () => {
  it("is one sentence on a morning with nothing behind it", () => {
    // The law this module is built on: a beat with nothing behind it is
    // skipped. A quiet morning is a greeting and silence — not a greeting
    // followed by four beats reporting that there is nothing to report.
    expect(parts(facts())).toEqual(["greeting"]);
  });

  it("greets him however little else there is to say", () => {
    expect(buildOpening(facts())[0]?.brief).toContain("Hey Boss");
  });

  describe("the closing recommendation", () => {
    it("is absent when the opening carried nothing to recommend against", () => {
      // It recommends ABOUT what she just said. Said nothing, recommends
      // nothing — this is the exact failure the beat was deleted for in its
      // first incarnation, and the reason it is gated rather than always on.
      expect(parts(facts())).not.toContain("recommendation");
    });

    it("appears once the opening actually carried something", () => {
      const withNews = facts({ pressing: ["A thing happened (Reuters)"] });
      expect(parts(withNews)).toContain("recommendation");
    });

    it("is the last thing she says", () => {
      const full = facts({
        monitors: [{ name: "the YouTube channel", update: "up 4%" }],
        pressing: ["A thing happened (Reuters)"],
        schedule: [{ title: "Deep work", starts_at_unix_ms: 0 }],
        overnight: [{ objective: "ship the fix", hers: true, worked: true }],
      });
      const order = spokenOrder(full);
      expect(order.at(-1)).toBe("recommendation");
    });

    it("asks exactly one question and puts it at the end", () => {
      const [closing] = buildOpening(
        facts({ pressing: ["A thing happened (Reuters)"] }),
      ).filter((beat) => beat.openingReceiptPart === "recommendation");
      expect(closing.brief).toContain("a single");
      expect(closing.brief).toContain("One question");
      expect(closing.brief).toMatch(/nothing after it/i);
    });

    it("is forbidden from padding itself to three items", () => {
      // His objection to the first version was not that it recommended, it
      // was that it recommended because a slot existed.
      const [closing] = buildOpening(
        facts({ pressing: ["A thing happened (Reuters)"] }),
      ).filter((beat) => beat.openingReceiptPart === "recommendation");
      expect(closing.brief).toMatch(/do not invent work/i);
      expect(closing.brief).toMatch(/only from what you have just told him/i);
    });
  });

  describe("the beats he ordered", () => {
    it("keeps his dictated order: greeting, monitors, pressing, schedule", () => {
      const full = facts({
        monitors: [{ name: "the YouTube channel", update: "up 4%" }],
        pressing: ["A thing happened (Reuters)"],
        schedule: [{ title: "Deep work", starts_at_unix_ms: 0 }],
      });
      expect(spokenOrder(full)).toEqual([
        "greeting",
        "monitors",
        "pressing",
        "schedule",
        "recommendation",
      ]);
    });

    it("counts what worked overnight and names only what did not", () => {
      const [beat] = buildOpening(
        facts({
          overnight: [
            { objective: "ship the fix", hers: true, worked: true },
            { objective: "ship the other fix", hers: true, worked: true },
            {
              objective: "read the goals file",
              hers: true,
              worked: false,
              outcome: "the sandbox denied Documents",
            },
          ],
        }),
      ).filter((each) => each.openingReceiptPart === "overnight");
      // The successes are a number; only the failure earns its words.
      expect(beat.brief).toContain("Finished and fine: 2");
      expect(beat.brief).toContain("the sandbox denied Documents");
      expect(beat.brief).not.toContain("ship the other fix");
    });

    it("does not turn unverified worker prose into either a success or a failure", () => {
      const [beat] = buildOpening(
        facts({
          overnight: [
            {
              objective: "change billing settings",
              hers: true,
              worked: false,
              verification: "unverified",
              outcome: "Worker returned unverified prose; completion claims are not established.",
            },
          ],
        }),
      ).filter((each) => each.openingReceiptPart === "overnight");

      expect(beat.brief).toContain("Finished and fine: 0");
      expect(beat.brief).toContain("Completion not established: 1");
      expect(beat.brief).toContain("do not call these done or failed");
      expect(beat.brief).not.toContain("change billing settings");
      expect(beat.brief).not.toContain("Nothing failed");
    });

    it("counts failures past the named limit instead of reading them all", () => {
      // Checked against a real morning of his: thirty-six eligible failures
      // would otherwise be a two-minute recitation of bad news at the door.
      const many = Array.from({ length: 9 }, (_, index) => ({
        objective: `job ${index}`,
        hers: true,
        worked: false,
        outcome: "it broke",
      }));
      const [beat] = buildOpening(facts({ overnight: many })).filter(
        (each) => each.openingReceiptPart === "overnight",
      );
      expect(beat.brief).toContain("job 0");
      expect(beat.brief).not.toContain("job 8");
      expect(beat.brief).toContain("6 other failures");
    });
  });

  it("greets by the clock", () => {
    expect(timeOfDay(8)).toBe("morning");
    expect(timeOfDay(13)).toBe("afternoon");
    expect(timeOfDay(20)).toBe("evening");
  });
});
