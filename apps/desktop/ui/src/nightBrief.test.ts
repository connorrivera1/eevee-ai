import { describe, expect, it } from "vitest";
import { nightBriefLines, nightSummarySegments } from "./nightBrief";
import type { DeferredNightItem, NightSummary } from "./quietHours";

function item(
  text: string,
  disposition: DeferredNightItem["disposition"],
  trust: DeferredNightItem["trust"] = "untrusted_external",
): DeferredNightItem {
  return {
    id: `${disposition}-${text}`,
    at_unix_ms: 0,
    text,
    source: "Reuters",
    trust,
    disposition,
  };
}

function summary(overrides: Partial<NightSummary> = {}): NightSummary {
  return {
    reportable: true,
    handled: [],
    needs_owner: [],
    informational: [],
    dropped: 0,
    headline: "quiet",
    ...overrides,
  };
}

describe("nightBriefLines", () => {
  it("says a decision in full — there is no short version of one", () => {
    const lines = nightBriefLines(
      summary({
        needs_owner: [item("The Stripe webhook secret expires Thursday.", "needs_owner", "runtime_observed")],
      }),
    );
    expect(lines).toContain("The Stripe webhook secret expires Thursday.");
  });

  it("counts a long night instead of reading it out", () => {
    // The owner's report of the old behaviour: "it just doesn't stop talking
    // about the news, it gave me like 20 different things."
    const many = Array.from({ length: 20 }, (_, index) =>
      item(`headline number ${index}`, "informational"),
    );
    const lines = nightBriefLines(summary({ informational: many }));

    expect(lines.length).toBeLessThanOrEqual(3);
    expect(lines.join(" ")).toContain("20 other things");
    // Still leaves him the choice rather than deciding he does not want it.
    //
    // Asserted as the FACT, not the sentence. This pinned the literal words
    // "go through the rest", which is what made them a script: `nightBriefLines`
    // now produces material for her to say in her own words (see
    // `nightSummaryBrief`), so the rule is that the availability of the rest is
    // conveyed, not that it is conveyed in this phrasing.
    expect(lines.join(" ").toLowerCase()).toContain("the rest");
  });

  it("says the provenance once, not once per item", () => {
    // The second complaint: "it keeps saying 'From x news, unverified' like
    // it's so annoying." The claim is still made — once, over the whole set.
    const many = Array.from({ length: 12 }, (_, index) =>
      item(`headline ${index}`, "informational"),
    );
    const spoken = nightBriefLines(summary({ informational: many })).join(" ");

    expect(spoken).toContain("none of it verified");
    expect(spoken).not.toContain("From Reuters, unverified");
    // One qualifier for twelve items, not twelve.
    expect(spoken.match(/verified/gu) ?? []).toHaveLength(1);
  });

  it("names one or two rather than counting them", () => {
    const lines = nightBriefLines(
      summary({ informational: [item("the build passed", "informational", "runtime_observed")] }),
    );
    expect(lines).toContain("the build passed");
    expect(lines.join(" ")).not.toContain("other things");
  });

  it("qualifies a named feed item without the per-line tag", () => {
    const lines = nightBriefLines(
      summary({ informational: [item("a merger was reported", "informational")] }),
    );
    expect(lines[0]).toBe("a merger was reported");
    // The claim that has to survive is "this was not verified" — not the
    // particular sentence it used to be made in.
    expect(lines.join(" ").toLowerCase()).toContain("unverified");
  });

  it("does not claim nothing was verified when some of it was", () => {
    const mixed = [
      ...Array.from({ length: 4 }, (_, i) => item(`feed ${i}`, "informational")),
      ...Array.from({ length: 3 }, (_, i) => item(`local ${i}`, "handled", "runtime_observed")),
    ];
    const spoken = nightBriefLines(summary({ handled: mixed.slice(4), informational: mixed.slice(0, 4) })).join(" ");
    expect(spoken).toContain("4 of them unverified");
    expect(spoken).not.toContain("none of it verified");
  });

  it("still reports a capped night as capped", () => {
    const spoken = nightBriefLines(summary({ dropped: 6 })).join(" ");
    expect(spoken).toContain("6 more were dropped");
  });

  it("leads with what needs him, before the background", () => {
    const lines = nightBriefLines(
      summary({
        needs_owner: [item("the domain renewal failed", "needs_owner", "runtime_observed")],
        informational: Array.from({ length: 9 }, (_, i) => item(`story ${i}`, "informational")),
      }),
    );
    expect(lines[0]).toBe("the domain renewal failed");
  });

  it("says nothing at all about a genuinely quiet night", () => {
    expect(nightBriefLines(summary())).toEqual([]);
  });
});

describe("nightSummarySegments", () => {
  it("opens with the headline and keeps a quiet night to one line", () => {
    const segments = nightSummarySegments(summary({ headline: "nothing needed you" }));
    expect(segments).toHaveLength(1);
    expect(segments[0].text).toBe("Overnight: nothing needed you");
  });

  it("stays short even for a very loud night", () => {
    const segments = nightSummarySegments(
      summary({
        headline: "busy",
        informational: Array.from({ length: 40 }, (_, i) => item(`story ${i}`, "informational")),
        dropped: 12,
      }),
    );
    // Headline, the count, the offer, and the drop note. Not forty-one.
    expect(segments.length).toBeLessThanOrEqual(5);
  });
});
