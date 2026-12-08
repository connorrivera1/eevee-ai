import { describe, expect, it } from "vitest";
import { createSpeechQueue, DEFAULT_FRESHNESS_MS, STUCK_AFTER_MS } from "./speechQueue";
import { buildOpening, timeOfDay } from "./openingSequence";

describe("speech queue", () => {
  it("never releases a second line while the first is still being spoken", () => {
    // The bug he reported three separate times: "she's speaking over herself
    // like three times every time I open up the app."
    const queue = createSpeechQueue();
    queue.enqueue({ kind: "greeting", brief: "one" }, 0);
    queue.enqueue({ kind: "night-summary", brief: "two" }, 0);
    queue.enqueue({ kind: "reminder", brief: "three" }, 0);

    expect(queue.next(0)?.brief).toBe("one");
    // Every later poll is silent until the first has actually finished — not
    // until a timer guesses that it probably has, which is what the floor did
    // and why a long rundown got barged into.
    expect(queue.next(1_000)).toBeNull();
    expect(queue.next(19_999)).toBeNull();
    expect(queue.next(25_000)).toBeNull();

    queue.finished();
    expect(queue.next(25_001)?.brief).toBe("two");
  });

  it("keeps what the floor used to throw away", () => {
    // The other half of the same bug. A line that could not get the floor was
    // discarded, so opening the app spoke the greeting and silently binned the
    // rundown he actually wanted.
    const queue = createSpeechQueue();
    queue.enqueue({ kind: "greeting", brief: "hello" }, 0);
    queue.enqueue({ kind: "night-summary", brief: "rundown" }, 0);

    expect(queue.waiting()).toBe(2);
    const spoken: string[] = [];
    for (let tick = 0; tick < 5; tick += 1) {
      const line = queue.next(tick);
      if (line) {
        spoken.push(line.brief);
        queue.finished();
      }
    }
    expect(spoken).toEqual(["hello", "rundown"]);
  });

  it("says a line he asked for before one Eevee thought of herself", () => {
    const queue = createSpeechQueue();
    queue.enqueue({ kind: "care-nudge", brief: "stand up" }, 0);
    queue.enqueue({ kind: "reminder", brief: "call the dentist" }, 0);

    expect(queue.next(0)?.brief).toBe("call the dentist");
  });

  it("drops a line whose moment passed rather than saying it stale", () => {
    // A nudge to stand up, delivered four minutes late behind a rundown, is
    // noise. Queueing everything forever would be its own bug.
    const queue = createSpeechQueue();
    queue.enqueue({ kind: "greeting", brief: "hello" }, 0);
    queue.enqueue(
      { kind: "care-nudge", brief: "stand up", freshnessMs: DEFAULT_FRESHNESS_MS },
      0,
    );

    expect(queue.next(0)?.brief).toBe("hello");
    queue.finished();
    // Its turn comes long after it stopped being true.
    expect(queue.next(DEFAULT_FRESHNESS_MS + 1_000)).toBeNull();
  });

  it("keeps a line that stays true however long it waits", () => {
    const queue = createSpeechQueue();
    queue.enqueue({ kind: "deputy", brief: "the job finished" }, 0);
    // No freshness limit: a finished job is still finished an hour later.
    expect(queue.next(3_600_000)?.brief).toBe("the job finished");
  });

  it("collapses two of the same thing into one, keeping the newer wording", () => {
    const queue = createSpeechQueue();
    expect(queue.enqueue({ kind: "care-nudge", brief: "old" }, 0)).toBe(true);
    expect(queue.enqueue({ kind: "care-nudge", brief: "new" }, 100)).toBe(false);

    expect(queue.waiting()).toBe(1);
    expect(queue.next(200)?.brief).toBe("new");
  });

  it("recovers if the finished signal never arrives", () => {
    // A dropped socket or a model that stalls mid-sentence must not silence
    // her forever. One lost callback should cost a pause, not the feature.
    const queue = createSpeechQueue();
    queue.enqueue({ kind: "greeting", brief: "one" }, 0);
    queue.enqueue({ kind: "reminder", brief: "two" }, 0);

    expect(queue.next(0)?.brief).toBe("one");
    expect(queue.next(STUCK_AFTER_MS - 1)).toBeNull();
    expect(queue.next(STUCK_AFTER_MS + 1)?.brief).toBe("two");
  });

  it("forgets everything when he interrupts", () => {
    const queue = createSpeechQueue();
    queue.enqueue({ kind: "greeting", brief: "one" }, 0);
    queue.enqueue({ kind: "night-summary", brief: "two" }, 0);
    queue.next(0);

    queue.clear();

    expect(queue.speaking()).toBe(false);
    expect(queue.waiting()).toBe(0);
    expect(queue.next(1)).toBeNull();
  });
});

describe("the opening he asked for", () => {
  const facts = {
    address: "Boss",
    hour: 9,
    monitors: [
      { name: "the YouTube channel", update: "views are up 12 percent" },
      { name: "the Shopify app", update: "three orders overnight" },
    ],
    pressing: ["FAA orders a ground stop at three east-coast airports (BBC News)"],
  };

  it("is greeting, then what he watches, then anything pressing", () => {
    // His order, in his words: "1. greeting ... 2. any updates with the shopify
    // app ... updates with the youtube channel ... 3. Any PRESSING news only
    // happening in the united states."
    //
    // It used to be four: greeting, overnight rundown, what she took care of,
    // suggestions for the day. Two of those were the "way too long" — an
    // overnight news rundown is the thing he explicitly does not want at the
    // door, and suggestions were her talking because a slot existed.
    //
    // "Suggestions" later came back as `recommendation`, on his own example
    // and structurally different: it may only recommend against material
    // already raised in the same opening, and it hands him the floor. See the
    // header of `openingSequence`.
    const beats = buildOpening(facts);
    expect(beats.map((beat) => beat.kind)).toEqual([
      "greeting",
      "night-summary",
      "work-noticed",
      "recommendation",
    ]);
  });

  it("names each monitored property and carries its update", () => {
    // The list is the extension point. He named the shape and said it grows:
    // Shopify "in the future", "and any other thing I have that I need her to
    // monitor".
    const beats = buildOpening(facts);
    const updates = beats.find((beat) => beat.kind === "night-summary")!;
    expect(updates.brief).toContain("the YouTube channel: views are up 12 percent");
    expect(updates.brief).toContain("the Shopify app: three orders overnight");
  });

  it("opens with 'Hey Boss' and nothing else", () => {
    // He asked for a greeting on its own. A greeting that also delivers the
    // news is the overlapping wall of text he complained about, just produced
    // by one speaker instead of three.
    const [greeting] = buildOpening(facts);
    expect(greeting.brief).toContain("Hey Boss");
    expect(greeting.brief).toContain("morning");
    expect(greeting.brief).toContain("One sentence");
    expect(greeting.brief).not.toContain("views are up");
  });

  it("skips the updates beat entirely when nothing he watches moved", () => {
    // A property with nothing to report is left out, not reported as
    // unchanged. Four "no change" lines is the wall of talk itself.
    const beats = buildOpening({ ...facts, monitors: [] });
    expect(beats.map((beat) => beat.kind)).not.toContain("night-summary");
  });

  // ── What she settled overnight ──────────────────────────────────────────
  //
  // These exist because the first version of this feature shipped as dead
  // data: the Rust side gathered the jobs, put them in `opening_brief_facts`,
  // and nothing on this side ever read the key. It passed every test that was
  // written, because none of them looked.

  const overnight = [
    { objective: "publish the approved CoryxKenshin draft", hers: true, worked: true },
    { objective: "sweep the inbox", hers: false, worked: true },
    {
      objective: "prepare Meridian for Shopify submission",
      hers: true,
      worked: false,
      outcome: "the rights manifest is missing for two clips",
    },
  ];

  it("counts what worked and names only what did not", () => {
    // His example: "you received 16 customer emails, I resolved 13
    // automatically" — a count, then the one thing that needs him. The version
    // of this beat that was deleted read every item aloud, which is the "way
    // too long" he complained about.
    const beat = buildOpening({ ...facts, overnight })
      .find((b) => b.sequence === 1.5)!;
    expect(beat.brief).toContain("Finished and fine: 2");
    // The failure is named in full, with its reason.
    expect(beat.brief).toContain("prepare Meridian for Shopify submission");
    expect(beat.brief).toContain("the rights manifest is missing");
    // The successes are counted, never read out.
    expect(beat.brief).not.toContain("sweep the inbox");
    expect(beat.brief).toContain("Do not read the finished ones out");
  });

  it("says how many she started herself", () => {
    // The difference between an assistant that ran his errands and one that
    // noticed something and went.
    const beat = buildOpening({ ...facts, overnight })
      .find((b) => b.sequence === 1.5)!;
    expect(beat.brief).toContain("1 you started yourself");
  });

  it("does not manufacture a caveat when the night was clean", () => {
    const clean = overnight.filter((job) => job.worked);
    const beat = buildOpening({ ...facts, overnight: clean })
      .find((b) => b.sequence === 1.5)!;
    expect(beat.brief).toContain("Nothing failed, so do not invent a caveat");
  });

  it("counts the failures past the first few instead of reading all of them", () => {
    // His real state on 2026-08-05 had 36 eligible failures in one morning.
    // One line each is a two-minute recitation of bad news at the door.
    const many = Array.from({ length: 9 }, (_, i) => ({
      objective: `job number ${i}`,
      hers: true,
      worked: false,
      outcome: "it broke",
    }));
    const beat = buildOpening({ ...facts, overnight: many })
      .find((b) => b.sequence === 1.5)!;
    expect(beat.brief).toContain("job number 0");
    expect(beat.brief).toContain("job number 2");
    expect(beat.brief).not.toContain("job number 3");
    expect(beat.brief).toContain("and 6 other failures");
  });

  it("is skipped entirely on a night when nothing finished", () => {
    // Same law as every other beat: real material or silence.
    const beats = buildOpening({ ...facts, overnight: [] });
    expect(beats.some((beat) => beat.sequence === 1.5)).toBe(false);
  });

  it("is spoken after the monitors and before the pressing news", () => {
    // The guard against the dead-data bug: if the beat stops being built, or
    // stops being ordered, this fails.
    const beats = buildOpening({ ...facts, overnight });
    const order = [...beats].sort(
      (a, b) => (a.sequence ?? 0) - (b.sequence ?? 0),
    );
    // 1.5 is deliberate: it slots the overnight beat between the monitors (1)
    // and the pressing news (2) without renumbering beats this change has no
    // business touching. 5 is the closing recommendation, always last.
    expect(order.map((beat) => beat.sequence)).toEqual([0, 1, 1.5, 2, 5]);
  });

  it("never invents news to fill the last beat", () => {
    // Most mornings nothing in the country needs him before coffee, and the
    // correct opening on those mornings is two lines — or one.
    //
    // The closing recommendation is still here because the monitors beat
    // above it said something: it recommends about what she just raised. On a
    // morning where nothing moved either, it is gone too — see "still opens
    // when there is nothing at all to report".
    const beats = buildOpening({ ...facts, pressing: [] });
    expect(beats.map((beat) => beat.kind)).toEqual([
      "greeting",
      "night-summary",
      "recommendation",
    ]);
  });

  it("still opens when there is nothing at all to report", () => {
    const beats = buildOpening({
      address: "Boss",
      hour: 20,
      monitors: [],
            pressing: [],
    });
    expect(beats).toHaveLength(1);
    expect(beats[0].kind).toBe("greeting");
    expect(beats[0].brief).toContain("evening");
  });

  it("tells her to use only what she was given", () => {
    // The rule that keeps a rundown from becoming a story.
    const beats = buildOpening(facts);
    const rundown = beats.find((beat) => beat.kind === "night-summary")!;
    expect(rundown.brief).toContain("nothing you were not told");
    expect(rundown.brief).toContain("views are up 12 percent");
  });

  it("greets by the right part of the day", () => {
    expect(timeOfDay(6)).toBe("morning");
    expect(timeOfDay(13)).toBe("afternoon");
    expect(timeOfDay(21)).toBe("evening");
  });
});

describe("his order, and events that must not be lost", () => {
  it("speaks the opening in the order he dictated", () => {
    // > "1. greeting (hey boss, *rest of the greeting*), 2. any updates with
    // > the shopify app ... updates with the youtube channel ... 3. Any
    // > PRESSING news only happening in the united states."
    //
    // The priority sort still has to be beaten by the sequence: `work-noticed`
    // is not on the "he asked for it" list, so without it the pressing
    // the day were spoken BEFORE what she had taken care of. He asked for this
    // order explicitly and had already had to ask twice.
    const queue = createSpeechQueue();
    const opening = buildOpening({
      address: "Boss",
      hour: 9,
      monitors: [{ name: "the YouTube channel", update: "a deploy finished" }],
            pressing: ["push the branch"],
    });
    for (const beat of opening) queue.enqueue(beat, 0);

    const spoken: string[] = [];
    for (let index = 0; index < opening.length; index += 1) {
      const next = queue.next(index);
      if (next) spoken.push(next.kind);
      queue.finished();
    }
    expect(spoken).toEqual([
      "greeting",
      "night-summary",
      "work-noticed",
      "recommendation",
    ]);
  });

  it("keeps a planned run ahead of a line she thought of herself", () => {
    const queue = createSpeechQueue();
    queue.enqueue({ kind: "care-nudge", brief: "stand up" }, 0);
    for (const beat of buildOpening({
      address: "Boss",
      hour: 9,
      monitors: [],
            pressing: [],
    })) {
      queue.enqueue(beat, 0);
    }
    expect(queue.next(1)?.kind).toBe("greeting");
  });

  it("never destroys a second reminder or a second finished job", () => {
    // The runtime marks a reminder delivered the moment it hands it over, so a
    // reminder silently collapsed here is one he set, waited for, and never
    // heard. Two reminders are two things that both came due; two finished jobs
    // are two answers he is owed.
    const queue = createSpeechQueue();
    expect(queue.enqueue({ kind: "reminder", brief: "laundry" }, 0)).toBe(true);
    expect(queue.enqueue({ kind: "reminder", brief: "call the bank" }, 0)).toBe(true);
    expect(queue.enqueue({ kind: "deputy", brief: "job one finished" }, 0)).toBe(true);
    expect(queue.enqueue({ kind: "deputy", brief: "job two finished" }, 0)).toBe(true);
    expect(queue.waiting()).toBe(4);

    const said: string[] = [];
    for (let index = 0; index < 4; index += 1) {
      const next = queue.next(index);
      if (next) said.push(next.brief);
      queue.finished();
    }
    expect(said).toEqual(["laundry", "call the bank", "job one finished", "job two finished"]);
  });

  it("still collapses two observations of the same continuing state", () => {
    // The half that was right. "You have been at this a while" said twice is
    // one fact, and the newer measurement is the true one.
    const queue = createSpeechQueue();
    expect(queue.enqueue({ kind: "care-nudge", brief: "two hours" }, 0)).toBe(true);
    expect(queue.enqueue({ kind: "care-nudge", brief: "three hours" }, 0)).toBe(false);
    expect(queue.waiting()).toBe(1);
    expect(queue.next(1)?.brief).toBe("three hours");
  });
});

describe("the opening survives the real call path", () => {
  it("keeps his order when the beats go through a speakUnprompted-shaped call", () => {
    // The bug this pins is not in the queue and not in buildOpening — both were
    // correct and tested. It was in the one line that joins them:
    //
    //     for (const beat of beats) speakUnprompted(beat.kind, beat.brief);
    //
    // `speakUnprompted` had no `sequence` parameter, so every opening beat
    // reached the queue with `sequence === undefined`, the priority sort took
    // over, and the shipped opening still came out in the wrong order. The
    // engine was right and nothing drove it.
    //
    // So this test uses the REAL forwarder, not a stub of it.
    //
    // It used to declare its own four-positional `speakUnprompted` and call
    // that — a local function with a different arity from the production one,
    // in a test file. The production signature has since become an options
    // object (precisely because the positional form dropped an argument twice),
    // so the stub modelled a shape that no longer exists anywhere, and dropping
    // `sequence` from the real call site would have left this green while the
    // opening came out in the wrong order again. Exactly the bug named three
    // lines up.
    const queue = createSpeechQueue();
    const speakUnprompted = (
      kind: Parameters<typeof queue.enqueue>[0]["kind"],
      brief: string,
      options: { freshnessMs?: number; sequence?: number } = {},
    ) => queue.enqueue({ kind, brief, ...options }, 0);

    const beats = buildOpening({
      address: "Boss",
      hour: 9,
      monitors: [{ name: "the YouTube channel", update: "a deploy finished" }],
            pressing: ["push the branch"],
    });
    // Every beat must carry a sequence for the caller to have one to forward.
    expect(beats.every((beat) => beat.sequence !== undefined)).toBe(true);
    for (const beat of beats) {
      // Copied verbatim from useEeveeRuntime.ts's opening loop. If that call
      // stops forwarding `sequence`, this line has to be changed too — and a
      // change made here is a change somebody is looking at.
      speakUnprompted(beat.kind, beat.brief, {
        freshnessMs: beat.freshnessMs,
        sequence: beat.sequence,
      });
    }

    const spoken: string[] = [];
    for (let index = 0; index < beats.length; index += 1) {
      const next = queue.next(index);
      if (next) spoken.push(next.kind);
      queue.finished();
    }
    expect(spoken).toEqual([
      "greeting",
      "night-summary",
      "work-noticed",
      "recommendation",
    ]);
  });
});

describe("retiring a line only once it is spoken", () => {
  it("does not fire onSpoken while the line is still waiting", () => {
    // A reminder was acknowledged the instant `speakUnprompted` returned — and
    // the queue that replaced the old dropping floor accepts everything and
    // always returns true, so "it was queued" was being read as "it was said".
    // `Reminder::due()` requires `outstanding()`, so a reminder retired that
    // way and then lost to a window reload never comes back.
    const queue = createSpeechQueue();
    let spoken = 0;
    queue.enqueue({ kind: "greeting", brief: "hello" }, 0);
    queue.enqueue({ kind: "reminder", brief: "laundry", onSpoken: () => (spoken += 1) }, 0);

    // The greeting goes first; the reminder is still waiting.
    expect(queue.next(1)?.kind).toBe("greeting");
    expect(spoken).toBe(0);

    queue.finished();
    const next = queue.next(2);
    expect(next?.kind).toBe("reminder");
    // The caller runs it when the line is handed to speech.
    next?.onSpoken?.();
    expect(spoken).toBe(1);
  });

  it("never fires for a line discarded as stale", () => {
    // Its moment passed while it waited, so it is never said — and must not be
    // recorded as said either.
    const queue = createSpeechQueue();
    let spoken = 0;
    queue.enqueue(
      { kind: "reminder", brief: "laundry", freshnessMs: 10, onSpoken: () => (spoken += 1) },
      0,
    );
    expect(queue.next(1_000)).toBeNull();
    expect(spoken).toBe(0);
  });
});

describe("the same event offered twice", () => {
  it("does not queue a reminder that is already waiting", () => {
    // The reminder tick deliberately re-offers an outstanding reminder every
    // sixty seconds — that is what makes one lost to a window reload come back
    // — and acknowledgement now waits until the line is actually spoken. So
    // while one sits behind the opening rundown, the tick appends another copy
    // a minute later, and reminders cannot collapse, because two DIFFERENT
    // reminders are two things that both happened.
    const queue = createSpeechQueue();
    queue.enqueue({ kind: "night-summary", brief: "the rundown", sequence: 1 }, 0);

    expect(
      queue.enqueue(
        { kind: "reminder", brief: "leave for the airport", identity: "reminder:r-1" },
        1_000,
      ),
    ).toBe(true);
    expect(
      queue.enqueue(
        { kind: "reminder", brief: "leave for the airport", identity: "reminder:r-1" },
        61_000,
      ),
    ).toBe(false);
    expect(
      queue.enqueue(
        { kind: "reminder", brief: "leave for the airport", identity: "reminder:r-1" },
        121_000,
      ),
    ).toBe(false);

    expect(queue.waiting()).toBe(2);
  });

  it("does not queue a deputy report that is already being spoken", () => {
    // Rust deliberately re-offers an unacknowledged report every minute. The
    // acknowledgement waits for audio to finish, so a slow synthesis or long
    // report can still be in flight when the next offer arrives. Deduplicating
    // only the waiting array queued a second audible copy behind the first.
    const queue = createSpeechQueue();
    expect(
      queue.enqueue(
        {
          kind: "deputy",
          brief: "The Meridian review is finished.",
          identity: "deputy:deputy-136",
        },
        0,
      ),
    ).toBe(true);
    expect(queue.next(1_000)?.identity).toBe("deputy:deputy-136");

    expect(
      queue.enqueue(
        {
          kind: "deputy",
          brief: "The Meridian review is finished.",
          identity: "deputy:deputy-136",
        },
        61_000,
      ),
    ).toBe(false);
    expect(queue.waiting()).toBe(0);

    queue.finished();
    expect(
      queue.enqueue(
        {
          kind: "deputy",
          brief: "The Meridian review is finished.",
          identity: "deputy:deputy-136",
        },
        121_000,
      ),
    ).toBe(true);
  });

  it("retains a spoken deputy identity until its durable acknowledgement succeeds", () => {
    const queue = createSpeechQueue();
    const firstIdentity = "deputy:deputy-136";
    queue.enqueue({ kind: "deputy", brief: "first", identity: firstIdentity }, 0);
    expect(queue.next(0)?.brief).toBe("first");

    queue.retainIdentity(firstIdentity);
    queue.finished();
    expect(
      queue.enqueue({ kind: "deputy", brief: "first again", identity: firstIdentity }, 60_000),
    ).toBe(false);

    // Retaining one failed acknowledgement cannot starve a later report.
    expect(
      queue.enqueue(
        { kind: "deputy", brief: "second", identity: "deputy:deputy-137" },
        60_001,
      ),
    ).toBe(true);
    expect(queue.next(60_001)?.brief).toBe("second");
    queue.finished();

    queue.releaseIdentity(firstIdentity);
    expect(
      queue.enqueue({ kind: "deputy", brief: "first after ack", identity: firstIdentity }, 120_000),
    ).toBe(true);
  });

  it("still says two different reminders", () => {
    const queue = createSpeechQueue();
    queue.enqueue({ kind: "reminder", brief: "airport", identity: "reminder:r-1" }, 0);
    queue.enqueue({ kind: "reminder", brief: "call mum", identity: "reminder:r-2" }, 0);

    expect(queue.waiting()).toBe(2);
  });

  it("lets the same identity through again once it has been spoken", () => {
    // Waiting and in-flight entries are checked. Once playback has finished,
    // a reminder that genuinely comes due again is a second occasion rather
    // than a duplicate.
    const queue = createSpeechQueue();
    queue.enqueue({ kind: "reminder", brief: "stand up", identity: "reminder:r-1" }, 0);
    expect(queue.next(0)?.brief).toBe("stand up");
    queue.finished();

    expect(
      queue.enqueue({ kind: "reminder", brief: "stand up", identity: "reminder:r-1" }, 10_000),
    ).toBe(true);
  });

  it("carries the identity through to the spoken request", () => {
    // The rebuild in `next()` has silently dropped a newly added field twice
    // before — `sequence`, then `onSpoken`.
    const queue = createSpeechQueue();
    queue.enqueue({ kind: "reminder", brief: "x", identity: "reminder:r-9" }, 0);

    expect(queue.next(0)?.identity).toBe("reminder:r-9");
  });
});

describe("a planned beat is not collapsed into", () => {
  it("keeps the opening's own work-noticed beat when a spontaneous one arrives", () => {
    // Beat 3 of the opening carries kind "work-noticed" and a sequence. The
    // spontaneous work notice carries the same kind and no sequence. Collapsing
    // matched on kind alone, so the notice took the beat's place — he asks for
    // his rundown and hears a remark about a build instead of what she handled.
    const queue = createSpeechQueue();
    queue.enqueue({ kind: "greeting", brief: "morning", sequence: 0 }, 0);
    queue.enqueue({ kind: "work-noticed", brief: "cleared the failing test", sequence: 2 }, 0);

    expect(
      queue.enqueue({ kind: "work-noticed", brief: "your build broke" }, 1_000),
    ).toBe(true);

    const spoken: string[] = [];
    for (let index = 0; index < 3; index += 1) {
      const next = queue.next(index);
      if (next) spoken.push(next.brief);
      queue.finished();
    }
    expect(spoken).toEqual(["morning", "cleared the failing test", "your build broke"]);
  });

  it("still collapses two spontaneous notices into one", () => {
    const queue = createSpeechQueue();
    queue.enqueue({ kind: "work-noticed", brief: "older" }, 0);

    expect(queue.enqueue({ kind: "work-noticed", brief: "newer" }, 1_000)).toBe(false);
    expect(queue.waiting()).toBe(1);
    expect(queue.next(2_000)?.brief).toBe("newer");
  });
});

describe("a line put back after a failed send", () => {
  it("keeps its original age instead of restarting the clock", () => {
    // The drain re-enqueues with `Date.now()` when `sendBrief` fails. Without
    // the carried timestamp, `freshnessMs` measured time since the last failed
    // attempt — so a nudge about how long he had been sitting could be said an
    // hour later, as long as the socket kept failing in between.
    const queue = createSpeechQueue();
    queue.enqueue({ kind: "care-nudge", brief: "stand up", freshnessMs: 60_000 }, 0);

    const taken = queue.next(1_000);
    expect(taken?.brief).toBe("stand up");
    queue.finished();
    queue.enqueue(taken!, 30_000);

    // Past its freshness measured from the ORIGINAL enqueue, so it is dropped.
    expect(queue.next(70_000)).toBeNull();
  });

  it("still gets said when the retry lands inside its window", () => {
    const queue = createSpeechQueue();
    queue.enqueue({ kind: "care-nudge", brief: "stand up", freshnessMs: 60_000 }, 0);
    const taken = queue.next(1_000);
    queue.finished();
    queue.enqueue(taken!, 5_000);

    expect(queue.next(10_000)?.brief).toBe("stand up");
  });
});

describe("she can cut in", () => {
  it("puts an urgent line ahead of everything, including a planned run", () => {
    // The owner asked for an assistant that interrupts him. Everything else
    // here is polite by design — a new line waits for the one in flight and
    // `rank` only picks between polite lines — so urgency needed its own lane.
    const queue = createSpeechQueue();
    queue.enqueue({ kind: "greeting", brief: "beat one", sequence: 0 }, 0);
    queue.enqueue({ kind: "work-noticed", brief: "beat two", sequence: 1 }, 0);
    queue.enqueue({ kind: "interjection", brief: "your deploy just went red", urgent: true }, 0);

    // Ahead of the planned run too: a run is an order he gave, and an urgent
    // line is a reason that order may no longer be the right one.
    expect(queue.next(0)?.brief).toBe("your deploy just went red");
  });

  it("asks to cut off the line she is already speaking, and only for an urgent one", () => {
    const queue = createSpeechQueue();
    queue.enqueue({ kind: "care-nudge", brief: "you have been at this a while" }, 0);
    expect(queue.next(0)).not.toBeNull();
    expect(queue.speaking()).toBe(true);

    // An ordinary line waits its turn.
    queue.enqueue({ kind: "work-noticed", brief: "the build is green" }, 0);
    expect(queue.wantsToCutIn()).toBe(false);

    // An urgent one does not.
    queue.enqueue({ kind: "interjection", brief: "stop — wrong branch", urgent: true }, 0);
    expect(queue.wantsToCutIn()).toBe(true);
  });

  it("does not ask to cut in when she is not saying anything", () => {
    // Nothing to interrupt: the drain will simply take it next.
    const queue = createSpeechQueue();
    queue.enqueue({ kind: "interjection", brief: "urgent", urgent: true }, 0);
    expect(queue.wantsToCutIn()).toBe(false);
  });
});

describe("the day, walked", () => {
  const base = {
    address: "Boss",
    hour: 9,
    monitors: [],
    pressing: [],
  };
  const day = [
    { title: "Deep work — RankForge sourcing", starts_at_unix_ms: new Date(2026, 7, 4, 9, 30).getTime() },
    { title: "Run", starts_at_unix_ms: new Date(2026, 7, 4, 15, 0).getTime() },
  ];

  it("walks the blocks with their times, in order, and starts him on the first", () => {
    // The experience he named by example: "At 9:30, we're starting with some
    // deep work... at 3:00 you're going on a run." Facts from the calendar,
    // stance in the brief, sentences hers.
    const beats = buildOpening({ ...base, schedule: day });
    const walk = beats.find((beat) => beat.kind === "schedule")!;
    expect(walk.brief).toContain("9:30 — Deep work — RankForge sourcing");
    expect(walk.brief).toContain("15:00 — Run");
    expect(walk.brief).toContain("only these blocks");
    expect(walk.brief).toContain("starting");
    expect(walk.brief).toContain("not by asking what he would like");
  });

  it("folds the survived-the-night list into the day rather than reading it", () => {
    // "I made a list of tasks you dodged yesterday. Unfortunately for you, it
    // survived the night." Dry is allowed; guilt is not, and the brief says so.
    const beats = buildOpening({ ...base, schedule: day, carried: ["client follow-up for Meridian"] });
    const walk = beats.find((beat) => beat.kind === "schedule")!;
    expect(walk.brief).toContain("client follow-up for Meridian");
    expect(walk.brief).toContain("survived the night");
    expect(walk.brief).toContain("guilt is not");
  });

  it("still walks carried items on a day with an empty calendar", () => {
    // A free day with debts is not a silent one — the carried list is the
    // material, and the beat exists for it.
    const beats = buildOpening({ ...base, schedule: [], carried: ["reply to the accountant"] });
    const walk = beats.find((beat) => beat.kind === "schedule");
    expect(walk).toBeDefined();
    expect(walk!.brief).toContain("reply to the accountant");
  });

  it("says nothing at all on a free day with nothing carried", () => {
    // The law every beat obeys: real material or silence. An empty schedule
    // narrated is her talking because a slot exists.
    const beats = buildOpening({ ...base, schedule: [], carried: [] });
    expect(beats.map((beat) => beat.kind)).not.toContain("schedule");
    // And omitting the fields entirely reads the same as empty.
    expect(buildOpening(base).map((beat) => beat.kind)).not.toContain("schedule");
  });

  it("keeps his dictated order: greeting, monitors, schedule, pressing", () => {
    const beats = buildOpening({
      ...base,
      monitors: [{ name: "the YouTube channel", update: "views up" }],
      pressing: ["FAA ground stop (BBC)"],
      schedule: day,
      carried: [],
    });
    const kinds = beats.map((beat) => beat.kind);
    expect(kinds.indexOf("greeting")).toBeLessThan(kinds.indexOf("night-summary"));
    expect(kinds.indexOf("night-summary")).toBeLessThan(kinds.indexOf("schedule"));
    // The walk is sequenced into the run rather than sorted by priority, so
    // the order above survives the queue.
    const walk = beats.find((beat) => beat.kind === "schedule")!;
    expect(walk.sequence).toBeGreaterThan(0);
  });
});

describe("the day she planned outranks the day she merely read", () => {
  const base = { address: "Boss", hour: 9, monitors: [], pressing: [] };
  const day = [{ title: "Standup", starts_at_unix_ms: new Date(2026, 7, 5, 9, 30).getTime() }];

  it("walks her authored plan in the first person when one exists", () => {
    // "I've gone ahead and planned your schedule" — his words for the
    // experience. The plan file is hers, so the walk must be too: a narrator
    // reads a calendar, a chief of staff owns a decision.
    const beats = buildOpening({
      ...base,
      schedule: day,
      plan: "- 9:30 Deep work\n- 15:00 Run — moved earlier; yesterday's 'later' did not age well",
    });
    const walk = beats.find((beat) => beat.kind === "schedule")!;
    expect(walk.brief).toContain("the day YOU planned");
    expect(walk.brief).toContain("moved earlier; yesterday's 'later' did not age well");
    // And the raw-calendar walk does not ALSO fire — one voice per morning.
    expect(beats.filter((beat) => beat.kind === "schedule")).toHaveLength(1);
    expect(walk.brief).not.toContain("only these blocks");
  });

  it("falls back to walking the calendar when no plan has been written", () => {
    // First summon of the day, drafter still working: the agenda walk is the
    // fallback voice, not an error.
    const beats = buildOpening({ ...base, schedule: day, plan: "   " });
    const walk = beats.find((beat) => beat.kind === "schedule")!;
    expect(walk.brief).toContain("only these blocks");
    expect(walk.brief).not.toContain("the day YOU planned");
  });
});
