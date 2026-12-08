import { describe, expect, it } from "vitest";
import { isMoreOnTopicIntent, isStoryLocationIntent, detectNewsTopic, isNewsIntent} from "./jarvisHudModel";
import { isSchedulePresentationIntent } from "./presentation/schedulePresentation";
import {
  coverageQuery,
  isCoverageRequest,
  parseCoverageRequest,
  isBareNewsRequest,
  isStopListeningIntent,
} from "./coverageRequest";

describe("isCoverageRequest", () => {
  it("recognises a request to be shown something", () => {
    for (const text of [
      "show me how the United States is responding",
      "can you show me where this is happening",
      "take me back to the United States",
      "pull up clips of what Trump is saying",
      "find me other angles on this",
      "any coverage from Tehran",
      "show me Washington's response",
    ]) {
      expect(isCoverageRequest(text), text).toBe(true);
    }
  });

  // The distinction that matters: a question gets a sentence, a request gets
  // panels. Getting it wrong either floods the screen for every question or
  // answers "show me" with prose.
  it("leaves a plain question to be answered in speech", () => {
    for (const text of [
      "how bad is that actually",
      "who reported it",
      "why did they do that",
      "is anyone hurt",
      "how many people were evacuated",
      // A bare pivot is a question, not a request for panels. The line is
      // drawn at an explicit imperative on purpose: "what about Washington"
      // most often wants a sentence, and if he wants the screen he says so.
      "what about Washington",
      "what about the US response",
    ]) {
      expect(isCoverageRequest(text), text).toBe(false);
    }
  });
});

describe("parseCoverageRequest", () => {
  it("strips the part addressed to Eevee and keeps the subject", () => {
    expect(parseCoverageRequest("show me how the United States is responding").angle)
      .toBe("how the United States is responding");
    expect(parseCoverageRequest("can you pull up what Trump is saying").angle)
      .toBe("what Trump is saying");
  });

  it("strips stacked openers, which is how people actually speak", () => {
    const parsed = parseCoverageRequest(
      "okay now can you show me how the US government is responding please",
    );
    expect(parsed.angle).toBe("how the US government is responding");
  });

  it("finds the place the request names", () => {
    expect(parseCoverageRequest("take me back to the United States").place)
      .toBe("United States");
    expect(parseCoverageRequest("show me coverage from Tehran").place)
      .toBe("Tehran");
  });

  it("reports no place when the request only changes the angle", () => {
    // A perfectly ordinary request: stay where you are, show something else.
    expect(parseCoverageRequest("show me other angles on this").place).toBeNull();
    expect(parseCoverageRequest("pull up more clips").place).toBeNull();
  });

  it("keeps a named person in the angle rather than mistaking them for a place", () => {
    const parsed = parseCoverageRequest(
      "show me what President Trump and JD Vance are saying",
    );
    expect(parsed.angle).toContain("Trump");
    expect(parsed.angle).toContain("Vance");
    // A title attached to a name is never a place.
    expect(parsed.place).not.toBe("President Trump");
  });
});

describe("coverageQuery", () => {
  it("anchors the owner's words to the topic in play", () => {
    const query = coverageQuery(
      "Iran conflict",
      parseCoverageRequest("show me how the United States is responding"),
    );
    expect(query).toContain("Iran");
    expect(query).toContain("United States");
    expect(query).toContain("responding");
  });

  it("does not repeat the topic when the owner named it himself", () => {
    const query = coverageQuery(
      "Iran",
      parseCoverageRequest("show me clips from Iran"),
    );
    expect(query.toLowerCase().split(/\s+/).filter((w) => w === "iran"))
      .toHaveLength(1);
  });

  it("works with no topic in play", () => {
    expect(coverageQuery(null, parseCoverageRequest("show me clips of Tehran")))
      .toContain("Tehran");
  });

  it("stays inside a sane length for a subprocess argument", () => {
    const long = "show me " + "coverage ".repeat(80);
    expect(coverageQuery("topic", parseCoverageRequest(long)).length)
      .toBeLessThanOrEqual(160);
  });
});

describe("the news itself is not a coverage request", () => {
  it("routes the most ordinary thing he says to the rundown", () => {
    // "Pull up the news" contains "pull up", a coverage imperative, so the
    // coverage branch claimed it and ran a clip-and-map search for the literal
    // phrase "the news". The rundown he asked for sat further down the same
    // ladder and was never reached.
    for (const asked of [
      "pull up the news",
      "show me the news",
      "give me the headlines",
      "what's going on",
      "bring up the rundown",
      "show me today's top stories",
    ]) {
      expect(isBareNewsRequest(asked)).toBe(true);
    }
  });

  it("still treats a named subject as coverage", () => {
    // The distinction is not the verb — it is whether anything is left once
    // the verb and the word "news" are removed.
    for (const asked of [
      "pull up the news on the Seattle shooting",
      "show me clips of the wildfire",
      "show me what is happening in Seattle",
      "bring up coverage of the rate decision",
    ]) {
      expect(isBareNewsRequest(asked)).toBe(false);
      expect(isCoverageRequest(asked)).toBe(true);
    }
  });

  it("is not fooled by an empty or address-only sentence", () => {
    expect(isBareNewsRequest("")).toBe(false);
    expect(isBareNewsRequest("hey Eevee")).toBe(false);
  });
});

describe("what the coverage branch must not claim", () => {
  // The coverage branch sits near the top of App.tsx's intent ladder and
  // returns true, which ends the ladder — so anything it claims wrongly makes
  // the branch written for that sentence unreachable. Three separate features
  // were dead this way at once.
  //
  // Modelled here as the exact predicate App.tsx now uses, so the routing is
  // testable without rendering the app.
  const coverageClaims = (
    text: string,
    { hasSubject = false }: { hasSubject?: boolean } = {},
  ) =>
    isCoverageRequest(text)
    && !isStoryLocationIntent(text)
    && !isBareNewsRequest(text)
    && !(hasSubject && isMoreOnTopicIntent(text))
    && !isSchedulePresentationIntent(text);

  it("leaves the pager alone when something is already on screen", () => {
    // "Show me more clips" contains "show me", so coverage claimed it and ran
    // a cold search for the literal word "clips" — while the pager written for
    // exactly that sentence sat below, unreachable.
    for (const asked of ["show me more clips", "show me more on that", "give me more coverage"]) {
      expect(coverageClaims(asked, { hasSubject: true })).toBe(false);
      expect(isMoreOnTopicIntent(asked)).toBe(true);
    }
  });

  it("still searches cold when there is nothing to page", () => {
    // The guard must not swallow the case it was not written for: with no
    // subject in play the pager would refuse this, so coverage should take it.
    expect(coverageClaims("show me more clips", { hasSubject: false })).toBe(true);
  });

  it("leaves her own surfaces alone", () => {
    for (const asked of ["show me my schedule", "show me the timeline"]) {
      expect(coverageClaims(asked)).toBe(false);
      expect(isSchedulePresentationIntent(asked)).toBe(true);
    }
  });

  it("still claims what it is actually for", () => {
    for (const asked of [
      "show me what is happening in Seattle",
      "pull up the news on the Seattle shooting",
      "bring up coverage of the rate decision",
    ]) {
      expect(coverageClaims(asked)).toBe(true);
    }
  });
});

describe("stop listening", () => {
  it("closes the microphone when he says so, in the words he'd use", () => {
    for (const asked of [
      "mute yourself",
      "stop listening",
      "Eevee, stop listening",
      "turn the mic off",
      "turn off the mic",
      "silence yourself",
      "close the microphone",
      "quit listening",
    ]) {
      expect(isStopListeningIntent(asked)).toBe(true);
    }
  });

  it("does not fire on a sentence about anything else", () => {
    // A bare "stop" is how he interrupts a sentence, and barge-in already
    // handles that — treating it as "close the microphone" would end the
    // conversation every time he cut her off.
    //
    // "Turn off the lights" is the one that matters most: an earlier draft had
    // a bare `turn (?:off|...)` alternative and matched it, so a sentence about
    // his house would have shut her microphone.
    for (const asked of [
      "stop",
      "stop that run",
      "stop the music",
      "what are you listening to",
      "turn off the lights",
      "turn the lights off",
      "turn off the tv",
    ]) {
      expect(isStopListeningIntent(asked)).toBe(false);
    }
  });

  it("ignores punctuation and either apostrophe", () => {
    expect(isStopListeningIntent("Eevee — mute yourself.")).toBe(true);
    expect(isStopListeningIntent("  STOP LISTENING  ")).toBe(true);
  });
});

describe("every way he asks for the news reaches the rundown", () => {
  // Two branches claimed this sentence before the rundown branch could.
  //
  // First the coverage branch, because "pull up" is a coverage imperative — so
  // she ran a clip-and-map search for the literal phrase "the news".
  //
  // Then, once that was guarded, `detectNewsTopic` claimed it: it captures
  // whatever precedes the word "news" unless the opener is on a short
  // allowlist, and "pull up" is not on it — so the topic came out as
  // **"pull up the"** and she went looking for stories about a verb phrase.
  // Only "show me the news" ever worked, because "show me" happens to be on
  // that allowlist.
  const routesToRundown = (text: string) =>
    isBareNewsRequest(text) || detectNewsTopic(text) === null;

  it("routes every ordinary phrasing to the rundown", () => {
    for (const asked of [
      "pull up the news",
      "bring up the news",
      "open the news",
      "get the news",
      "find the news",
      "put up the news",
      "show me the news",
      "give me the headlines",
    ]) {
      expect(isBareNewsRequest(asked)).toBe(true);
      expect(routesToRundown(asked)).toBe(true);
      expect(isNewsIntent(asked)).toBe(true);
    }
  });

  it("still sends a named topic to the topic branch", () => {
    for (const [asked, topic] of [
      ["show me the tesla news", "tesla"],
      ["any sports news", "sports"],
    ] as const) {
      expect(isBareNewsRequest(asked)).toBe(false);
      expect(detectNewsTopic(asked)).toBe(topic);
    }
  });
});
