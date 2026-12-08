import { describe, expect, it } from "vitest";
import {
  isConfidentMatch,
  locationCandidates,
  mostProminentPlace,
  zoomForPlace,
} from "./storyLocation";

const phrases = (title: string, summary = "") =>
  locationCandidates(title, summary).map((candidate) => candidate.phrase);

describe("locationCandidates", () => {
  it("puts the place after a locative preposition first", () => {
    expect(
      phrases("Wildfires force evacuations near Bordeaux")[0],
    ).toBe("Bordeaux");
    expect(
      phrases("Thousands displaced by flooding in Valencia")[0],
    ).toBe("Valencia");
  });

  it("beats a person named first by a place named later", () => {
    // The failure this ranking exists to prevent: flying the map to whatever
    // proper noun happened to open the sentence.
    const ranked = phrases(
      "Emmanuel Macron visits fire crews in Marseille",
    );
    expect(ranked[0]).toBe("Marseille");
  });

  it("keeps multi-word place names whole", () => {
    expect(phrases("Storm damage across New South Wales")[0])
      .toBe("New South Wales");
    expect(phrases("Landslide closes roads on the Isle of Man")).toContain(
      "Isle of Man",
    );
  });

  it("splits on punctuation rather than gluing two places together", () => {
    const ranked = phrases("Protests in Bordeaux, France enter a second week");
    expect(ranked).toContain("Bordeaux");
    expect(ranked).toContain("France");
    expect(ranked).not.toContain("Bordeaux France");
  });

  it("never proposes a newsroom", () => {
    // Every one of these is also a real place somewhere, which is exactly why
    // they have to be excluded by name rather than left to the geocoder.
    for (const title of [
      "Reuters reports a fresh round of talks",
      "BBC World speaks to survivors",
      "Sky News obtains the memo",
    ]) {
      expect(phrases(title), title).toHaveLength(0);
    }
  });

  it("never proposes an institution that resolves to a real town", () => {
    // Congress is a town in Arizona; Parliament would send the map to Canada.
    expect(phrases("Congress passes the spending bill")).toHaveLength(0);
    expect(phrases("Parliament rejects the amendment")).toHaveLength(0);
    expect(phrases("The Pentagon confirms the deployment")).toHaveLength(0);
  });

  it("never proposes an organisation", () => {
    expect(phrases("Rivian Motors cuts its outlook")).not.toContain(
      "Rivian Motors",
    );
    expect(phrases("Stanford University pauses the trial")).not.toContain(
      "Stanford University",
    );
  });

  it("never proposes a title attached to a name", () => {
    expect(phrases("President Lula opens the summit")).not.toContain(
      "President Lula",
    );
  });

  it("ignores acronyms, which are organisations as written", () => {
    expect(phrases("NATO expands the exercise")).toHaveLength(0);
    expect(phrases("OPEC holds output steady")).toHaveLength(0);
  });

  it("ignores a capitalised first word that is only sentence position", () => {
    expect(phrases("Breaking: markets fall")).toHaveLength(0);
    expect(phrases("Update on the recovery effort")).toHaveLength(0);
  });

  // Measured against the owner's own feed. Every one of these is a headline he
  // actually saw, and before the country corroborator two of the four gave the
  // map nothing to fly to — which is the entire reason his globe sat still
  // through a briefing that was supposed to visit each story in turn.
  it("places a story whose only mention of its country is the first word", () => {
    expect(phrases("Ghana mourns its tallest man")[0]).toBe("Ghana");
    expect(
      phrases("Burma approves death penalty for scammers after FBI's $8 billion crackdown"),
    ).toContain("Burma");
    expect(phrases("Iran expert brands Islamic Center of England a threat")).toContain("Iran");
  });

  // The country list is what makes the line above safe to relax: it is closed,
  // it changes about once a decade, and it cannot admit an ordinary English
  // word that happens to open a sentence. If this ever fails, the relaxation
  // has stopped being safe and the whole rule needs revisiting.
  it("still refuses an ordinary first word, country list or not", () => {
    expect(phrases("Rescue teams reach the last village")).toHaveLength(0);
    expect(phrases("Inflation slows for a third month")).toHaveLength(0);
    // A *city* leading a headline is the residual cost, still accepted. Better
    // "I can't place that one" than the map flying to the wrong continent.
    expect(phrases("Bordeaux burns as crews retreat")).toHaveLength(0);
  });

  it("blocks a newsroom wearing a possessive", () => {
    // "FBI" was blocked and "FBI's" was not, so the possessive form outranked
    // the actual country in the headline above.
    expect(phrases("Raids follow FBI's crackdown in Naples")).not.toContain("FBI's");
    expect(phrases("Raids follow FBI's crackdown in Naples")).toContain("Naples");
  });

  it("does not let the possessive strip disqualify a real place", () => {
    // The strip is for the check only. Martha's Vineyard is still a place.
    expect(phrases("Ferries halted at Martha's Vineyard")).toContain("Martha's Vineyard");
  });

  it("reads the summary when the headline names nowhere", () => {
    const ranked = phrases(
      "Rescue teams reach the last village",
      "Helicopters landed in Kathmandu on Tuesday carrying the injured.",
    );
    expect(ranked[0]).toBe("Kathmandu");
    expect(ranked).not.toContain("Tuesday");
  });

  it("prefers the headline's place over the summary's", () => {
    const ranked = phrases(
      "Evacuations ordered in Bordeaux",
      "Officials in Paris said the response was adequate.",
    );
    expect(ranked[0]).toBe("Bordeaux");
  });

  // Fail closed: the caller must be able to distinguish "nowhere named" from
  // "here is a weak guess", because a confidently wrong map is unfalsifiable
  // from the owner's side.
  it("returns nothing rather than guessing when no place is named", () => {
    expect(phrases("Inflation slows for a third month")).toHaveLength(0);
    expect(phrases("Shares fall on weaker guidance")).toHaveLength(0);
  });

  it("bounds how many candidates it proposes", () => {
    const ranked = phrases(
      "Talks in Geneva, Vienna, Doha, Cairo, Amman and Beirut continue",
    );
    expect(ranked.length).toBeLessThanOrEqual(4);
  });
});

describe("isConfidentMatch", () => {
  it("accepts an exact match, ignoring case and accents", () => {
    expect(isConfidentMatch("Bordeaux", "Bordeaux")).toBe(true);
    expect(isConfidentMatch("Zurich", "Zürich")).toBe(true);
    expect(isConfidentMatch("SAO PAULO", "São Paulo")).toBe(true);
  });

  it("accepts the resolved name appearing as a whole word in the phrase", () => {
    expect(isConfidentMatch("Greater Bordeaux", "Bordeaux")).toBe(true);
  });

  it("rejects a geocoder reaching for the nearest thing it could find", () => {
    // The failure this prevents: a surname resolving to a village nobody
    // meant, and Eevee then stating it as where the event happened.
    expect(isConfidentMatch("Chen", "Chenzhou")).toBe(false);
    expect(isConfidentMatch("Ken", "Kent")).toBe(false);
    expect(isConfidentMatch("Bordeaux", "Paris")).toBe(false);
  });
});


describe("zoomForPlace", () => {
  it("shows a country as a country", () => {
    expect(zoomForPlace({ population: 335_000_000, country: "United States" }))
      .toBeLessThan(6);
  });

  it("shows a large city at city scale", () => {
    const seattle = zoomForPlace({
      population: 750_000,
      admin1: "Washington",
      country: "United States",
    });
    expect(seattle).toBeGreaterThan(9);
    expect(seattle).toBeLessThan(11);
  });

  // "The exact area where it happened" — a named neighbourhood or district
  // resolves with little or no population, and that is the case where the
  // owner wants streets rather than a region.
  it("shows a neighbourhood close enough to read streets", () => {
    expect(zoomForPlace({ admin1: "Washington", country: "United States" }))
      .toBeGreaterThan(12);
  });

  it("never reaches the altitude the map surface is capped at for its own view", () => {
    // A widget may go closer than the surface, but not so close that the
    // basemap has nothing left to draw.
    for (const population of [0, 5_000, 90_000, 900_000, 9_000_000]) {
      expect(zoomForPlace({ population, admin1: "X" })).toBeLessThanOrEqual(13);
    }
  });
});

describe("mostProminentPlace", () => {
  it("takes the state over the village of the same name", () => {
    // The real collision, from the owner's screen: a story about Trump
    // National Golf Club in Los Angeles County put the camera on California,
    // Missouri — population ~4,000 — because the geocoder returned it first.
    const places = [
      { name: "California", admin1: "Missouri", population: 4_314 },
      { name: "California", admin1: "California", population: 39_237_836 },
    ];
    expect(mostProminentPlace(places)?.admin1).toBe("California");
  });

  it("keeps the geocoder's own order when nothing carries a population", () => {
    // No prominence data is not a licence to reshuffle: the geocoder's
    // ranking is the only signal left, so the first entry still wins.
    const places = [{ name: "Alpha" }, { name: "Beta" }];
    expect(mostProminentPlace(places)?.name).toBe("Alpha");
  });

  it("treats a missing population as zero rather than skipping the place", () => {
    // A sole result with no population must still be returned — returning
    // null here would silently drop every place a sparse gazetteer holds.
    expect(mostProminentPlace([{ name: "Only" }])?.name).toBe("Only");
    expect(
      mostProminentPlace([{ name: "Unknown" }, { name: "Known", population: 10 }])?.name,
    ).toBe("Known");
  });

  it("is null only for an empty set", () => {
    expect(mostProminentPlace([])).toBeNull();
  });
});
