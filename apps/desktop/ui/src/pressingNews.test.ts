import { describe, expect, it } from "vitest";
import {
  MAX_PRESSING_STORIES,
  PRESSING_WINDOW_MS,
  hasConsequence,
  isUnitedStates,
  pressingStories,
  sameStory,
} from "./pressingNews";
import type { AmbientNewsItem } from "./ambientHud";

const NOW = 1_785_700_000_000;

function story(
  title: string,
  source: string,
  agoMs = 60_000,
  summary = "",
): AmbientNewsItem {
  return {
    story_id: `${source}:${title}`,
    title,
    summary,
    source,
    url: `https://example.test/${encodeURIComponent(title)}`,
    published_at_unix_ms: NOW - agoMs,
    fetched_at_unix_ms: NOW,
  } as AmbientNewsItem;
}

describe("what counts as pressing", () => {
  it("says nothing on an ordinary morning", () => {
    // The common case, and the one his complaint is about. A feed full of
    // perfectly good journalism that does not need him before coffee produces
    // no beat at all.
    const items = [
      story("Museum reopens after a two-year refit", "NPR"),
      story("How a Vermont town rebuilt its high street", "BBC News"),
      story("Review: the week in television", "Fox News"),
    ];
    expect(pressingStories(items, NOW)).toEqual([]);
  });

  it("lets through something with consequences, in the United States", () => {
    const items = [
      story("FAA orders a ground stop at three east-coast airports", "NPR"),
      story("Museum reopens after a two-year refit", "BBC News"),
    ];
    const pressing = pressingStories(items, NOW);
    expect(pressing).toHaveLength(1);
    expect(pressing[0].title).toContain("ground stop");
  });

  it("lets through a story two independent outlets are both carrying", () => {
    // Corroboration is the strongest signal available that a story is not one
    // desk's filler — the same reason the life-safety gate reaches for it.
    const items = [
      story("Senate passes the spending package after an all-night session", "NPR"),
      story("Senate passes spending package following all-night session", "BBC News"),
    ];
    expect(pressingStories(items, NOW)).toHaveLength(1);
  });

  it("does not count one outlet repeating itself as corroboration", () => {
    const items = [
      story("Senate passes the spending package", "NPR"),
      story("Senate passes the spending package again", "NPR"),
    ];
    expect(pressingStories(items, NOW)).toEqual([]);
  });

  it("ignores anything outside the United States", () => {
    // "Any PRESSING news only happening in the united states."
    const items = [
      story("Emergency declared after flooding in Bavaria", "BBC News"),
      story("Emergency declared after flooding in Bavaria", "NPR"),
    ];
    expect(pressingStories(items, NOW)).toEqual([]);
  });

  it("ignores anything he could have read yesterday", () => {
    const stale = PRESSING_WINDOW_MS + 60_000;
    const items = [
      story("FAA orders a ground stop at three US airports", "NPR", stale),
      story("FAA orders ground stop at US airports", "BBC News", stale),
    ];
    expect(pressingStories(items, NOW)).toEqual([]);
  });

  it("treats a missing timestamp as unknown, not as breaking", () => {
    // A feed that stops stamping its items must not become a feed that is
    // always breaking news.
    const undated = {
      ...story("FAA orders a ground stop at three US airports", "NPR"),
      published_at_unix_ms: undefined,
    } as unknown as AmbientNewsItem;
    expect(pressingStories([undated], NOW)).toEqual([]);
  });

  it("says one event once, however many outlets carry it", () => {
    const items = [
      story("Supreme Court rules on the tariff case", "NPR"),
      story("Supreme Court rules in tariff case", "BBC News"),
      story("Supreme Court issues tariff case ruling", "Fox News"),
    ];
    expect(pressingStories(items, NOW)).toHaveLength(1);
  });

  it("never hands him more than he can hold at the door", () => {
    const items = [
      story("FAA orders a ground stop at US airports", "NPR"),
      story("Supreme Court rules on the tariff case", "BBC News"),
      story("Federal recall issued for a baby formula brand", "Fox News"),
      story("Wildfire evacuation ordered north of Denver", "NPR"),
    ];
    expect(pressingStories(items, NOW)).toHaveLength(MAX_PRESSING_STORIES);
  });

  it("is not fooled by a dramatic verb", () => {
    // "Slams", "blasts" and "erupts" are tabloid grammar, not consequence.
    expect(hasConsequence(story("Senator slams the proposal", "Fox News"))).toBe(false);
    expect(hasConsequence(story("Markets erupt after the comment", "Fox News"))).toBe(false);
  });

  it("recognises the country without being told its name", () => {
    expect(isUnitedStates(story("Congress returns from recess", "NPR"))).toBe(true);
    expect(isUnitedStates(story("Bundestag returns from recess", "BBC News"))).toBe(false);
  });

  // The two below are not hypotheticals. Both are from the first run of this
  // filter against his five real feeds, and both were wrong in a way no
  // hand-written fixture had caught.

  it("does not read a word ending in -us as the United States", () => {
    // `"us "` as a substring matched "campus ", "various ", "bonus " and
    // "focus ", so a large share of world news read as American. The BBC world
    // feed is 20 of the 90 items he gets.
    for (const title of [
      "Various ministers resign after the vote in Dublin",
      "Campus protests continue for a third day in Melbourne",
      "The bonus culture returns to the City of London",
    ]) {
      expect(isUnitedStates(story(title, "BBC News"))).toBe(false);
    }
  });

  it("counts a story datelined in a state as a United States story", () => {
    // The complement of the above, and the reason the fix is not just to drop
    // the short markers: an Ohio congresswoman's crash cleared the filter only
    // because the summary happened to use the word "congresswoman".
    expect(isUnitedStates(story("Ohio Rep hospitalized after a crash", "Fox News"))).toBe(true);
    expect(isUnitedStates(story("Shooting at an Idaho restaurant", "CBS News"))).toBe(true);
  });

  it("still catches a consequence word in the form a headline actually uses", () => {
    // The word-boundary fix above came within one commit of breaking these:
    // the list is written in stems, and "evacuat", "indict", "derail" and
    // "bankrupt" are not words. Five of these seven stopped matching.
    for (const title of [
      "Evacuations ordered north of Denver",
      "Former official indicted on federal charges",
      "The indictment was unsealed in Ohio",
      "Amtrak train derailed outside Toledo",
      "The Texas retailer filed for bankruptcy",
      "Federal recall widened to more lots",
      "Flooding closes highways across Missouri",
    ]) {
      expect(hasConsequence(story(title, "NPR"))).toBe(true);
    }
  });

  it("does not lead with something that has not happened yet", () => {
    // The real first pick was "AI kill switch bill could shut down rogue
    // models" — a bill, in committee, matching the consequence word "shut
    // down". That is his "nice to know when you view the news later" exactly.
    const items = [
      story("AI kill switch bill could shut down rogue models", "Fox News"),
      story("Senate weighs a federal recall of the formula brand", "NPR"),
    ];
    expect(pressingStories(items, NOW)).toEqual([]);
  });

  it("still lets through the real event a proposal was written about", () => {
    // The exclusion is on the title only. A story about something that HAPPENED
    // routinely says what it may lead to, and that must not disqualify it.
    const item = story(
      "Federal recall issued for a baby formula brand",
      "NPR",
      60_000,
      "Officials say the recall could expand to other lots.",
    );
    expect(pressingStories([item], NOW)).toHaveLength(1);
  });

  it("matches two write-ups of one event and not two different ones", () => {
    expect(
      sameStory(
        "Senate passes the spending package after an all-night session",
        "Senate passes spending package following all-night session",
      ),
    ).toBe(true);
    expect(
      sameStory("Senate passes the spending package", "House rejects the transit bill"),
    ).toBe(false);
  });
});
