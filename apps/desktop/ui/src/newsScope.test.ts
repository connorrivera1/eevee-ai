import { describe, expect, it } from "vitest";
import {
  describeNewsScope,
  isScopedAsk,
  liveChannelForScope,
  parseNewsScope,
  placeIsInScope,
  type NewsScope,
} from "./newsScope";

/** The three fields the fetch branches on, without the term list noise. */
function shape(scope: NewsScope) {
  return {
    topic: scope.topic,
    section: scope.section,
    region: scope.region,
    code: scope.region_code,
  };
}

describe("parseNewsScope", () => {
  it("reads the country out of the owner's own sentence", () => {
    // The complaint, verbatim in spirit: this used to extract nothing at all
    // for the region and hand "the united states" to a free-text search.
    for (const said of [
      "what's happening in the united states",
      "show me the news in the US",
      "what's going on in America right now",
      "give me US news",
    ]) {
      const scope = parseNewsScope(said);
      expect(scope.region, said).toBe("United States");
      expect(scope.region_code, said).toBe("US");
    }
  });

  it("carries enough terms to prove a headline is American without saying so", () => {
    const scope = parseNewsScope("what's happening in the united states");
    // The two that matter: the states, and the demonym. A filter holding only
    // "united states" throws away most of the country's own news.
    expect(scope.region_terms).toContain("idaho");
    expect(scope.region_terms).toContain("american");
    expect(scope.region_terms).toContain("usa");
    // Deduplicated and lowercased, because it is a matching list.
    expect(new Set(scope.region_terms).size).toBe(scope.region_terms.length);
    expect(scope.region_terms.every((term) => term === term.toLowerCase())).toBe(true);
  });

  it("routes a subject Google publishes a feed for to that feed", () => {
    expect(shape(parseNewsScope("sports news"))).toEqual({
      topic: null,
      section: "SPORTS",
      region: null,
      code: null,
    });
    expect(parseNewsScope("what's the latest in tech").section).toBe("TECHNOLOGY");
    expect(parseNewsScope("any business headlines").section).toBe("BUSINESS");
  });

  it("keeps the section and the region together when he names both", () => {
    expect(shape(parseNewsScope("show me US sports news"))).toEqual({
      topic: null,
      section: "SPORTS",
      region: "United States",
      code: "US",
    });
  });

  it("treats a state as its own region but keeps the American edition", () => {
    const scope = parseNewsScope("what's going on in Texas");
    expect(scope.region).toBe("Texas");
    // No code: Texas is not a country, so there is no edition of its own and
    // the geo feed is asked about Texas rather than about America.
    expect(scope.region_code).toBeNull();
  });

  it("proposes a city it has never heard of rather than giving up", () => {
    const scope = parseNewsScope("what's happening in Kalamazoo");
    expect(scope.region).toBe("Kalamazoo");
    expect(scope.region_code).toBeNull();
  });

  it("does not read a place out of a sentence that merely mentions one", () => {
    // "Turkey" is a country and a bird, and this is the reason the matcher
    // demands a locative preposition or an attached news noun.
    expect(parseNewsScope("why are turkey prices up this year").region).toBeNull();
    expect(parseNewsScope("tell me about jordan's game last night").region).toBeNull();
  });

  it("does not mistake the general ask for a place called The World", () => {
    const scope = parseNewsScope("what's happening in the world");
    expect(scope.region).toBeNull();
    // "World" IS a section, and that is the right reading of this sentence.
    expect(scope.section).toBe("WORLD");
  });

  it("leaves a bare ask completely unscoped", () => {
    for (const said of ["pull up the news", "what's the news", "headlines"]) {
      expect(shape(parseNewsScope(said)), said).toEqual({
        topic: null,
        section: null,
        region: null,
        code: null,
      });
      expect(isScopedAsk(parseNewsScope(said)), said).toBe(false);
    }
  });

  it("keeps a named subject as free text", () => {
    const scope = parseNewsScope("what's the latest on the Lakers");
    expect(scope.topic?.toLowerCase()).toContain("lakers");
    expect(scope.section).toBeNull();
  });

  it("does not duplicate the place as a topic as well as a region", () => {
    // `detectNewsTopic` answers "united states" for this sentence. Sending it
    // as BOTH the region and the search text is what produced the free-text
    // search this whole module exists to stop.
    const scope = parseNewsScope("what's the news in the united states");
    expect(scope.region).toBe("United States");
    expect(scope.topic).toBeNull();
  });

  it("does not duplicate a one-word section as a topic either", () => {
    expect(parseNewsScope("show me sports news").topic).toBeNull();
    // ...but a real subject that happens to contain a section word survives.
    const betting = parseNewsScope("what's the latest on sports betting legislation");
    expect(betting.topic).not.toBeNull();
  });

  it("labels the rundown with what was actually asked for", () => {
    expect(describeNewsScope(parseNewsScope("pull up the news"))).toBeNull();
    expect(describeNewsScope(parseNewsScope("show me US sports news")))
      .toBe("Sports in United States");
    expect(describeNewsScope(parseNewsScope("what's happening in Texas")))
      .toBe("Texas");
  });

  it("survives an empty or whitespace utterance", () => {
    expect(shape(parseNewsScope("   "))).toEqual({
      topic: null,
      section: null,
      region: null,
      code: null,
    });
  });
});

describe("placeIsInScope", () => {
  const athens = {
    name: "Athens",
    admin1: "Attica",
    country: "Greece",
    country_code: "GR",
  };
  const twinFalls = {
    name: "Twin Falls",
    admin1: "Idaho",
    country: "United States",
    country_code: "US",
  };

  it("keeps a US request out of Greece", () => {
    // The complaint, at the layer that moves the camera. Athens is genuinely
    // in the headline; it is still the wrong answer to "what's happening in
    // the United States".
    const scope = parseNewsScope("what's happening in the united states");
    expect(placeIsInScope(athens, scope)).toBe(false);
    expect(placeIsInScope(twinFalls, scope)).toBe(true);
  });

  it("lets everything through when he named no place", () => {
    const scope = parseNewsScope("pull up the news");
    expect(placeIsInScope(athens, scope)).toBe(true);
    expect(placeIsInScope(twinFalls, scope)).toBe(true);
  });

  it("matches a state by its admin area rather than its country", () => {
    const scope = parseNewsScope("what's going on in Texas");
    expect(placeIsInScope(
      { name: "Plano", admin1: "Texas", country: "United States", country_code: "US" },
      scope,
    )).toBe(true);
    // Same country, wrong state: he asked about Texas.
    expect(placeIsInScope(twinFalls, scope)).toBe(false);
  });

  it("fails open when the geocoder sent no country code", () => {
    // Discarding a correct place over a field the geocoder happened not to
    // send would leave the camera refusing to move for a story it placed
    // perfectly well.
    const scope = parseNewsScope("news in the united states");
    expect(placeIsInScope({ name: "Somewhere" }, scope)).toBe(true);
  });
});

describe("liveChannelForScope", () => {
  it("nudges the resolver toward the right side of the world", () => {
    expect(liveChannelForScope(parseNewsScope("news in Britain"))).toBe("Sky News");
    expect(liveChannelForScope(parseNewsScope("what's happening in Israel")))
      .toBe("Al Jazeera");
  });

  it("hands an unscoped or American ask back to the resolver's own ladder", () => {
    expect(liveChannelForScope(null)).toBe("live news");
    expect(liveChannelForScope(parseNewsScope("pull up the news"))).toBe("live news");
    expect(liveChannelForScope(parseNewsScope("US news"))).toBe("live news");
  });
});
