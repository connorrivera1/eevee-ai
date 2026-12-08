import { describe, expect, it } from "vitest";
import { deliverNudge, NUDGE_FRESHNESS_MS} from "./careNudge";

const idle = { voiceOpen: true, busy: false };

describe("deliverNudge", () => {
  it("speaks when she is open and nothing is in flight", () => {
    // The line this whole feature exists to produce. If this stops passing,
    // Eevee is back to being something that cannot do a single thing
    // unprompted.
    const delivery = deliverNudge("Four hours in Cursor, unbroken.", idle);
    expect(delivery.kind).toBe("speak");
  });

  it("keeps the measurement exactly as the runtime stated it", () => {
    // The figure is checked downstream by the voice guard. A brief that invited
    // rounding would produce a sentence that fails that check and gets dropped,
    // so the nudge would appear to fire and never be heard.
    const delivery = deliverNudge("Four hours in Cursor, unbroken.", idle);
    expect(delivery.kind === "speak" && delivery.brief).toContain(
      "Four hours in Cursor, unbroken.",
    );
    expect(delivery.kind === "speak" && delivery.brief).toMatch(/do not round it/u);
  });

  it("asks for a view rather than a readout", () => {
    // The correction. The old brief said "in ONE short sentence" and named the
    // figure as the payload, which has exactly one solution shape: telemetry.
    // He heard the result and said so. A stance is what he cannot get off his
    // own screen, and it is the only thing worth interrupting him for.
    const brief = deliverNudge("Four hours in Cursor.", idle);
    const text = brief.kind === "speak" ? brief.brief : "";
    expect(text).toMatch(/what you make of it, not what it is/u);
    expect(text).toMatch(/Dry, blunt, amused/u);
  });

  it("still bounds the length and forbids the assistant reflexes", () => {
    // Two sentences, not one — wit needs somewhere to land — but still bounded,
    // and still barred from the offer-of-help reflex that makes her a chatbot.
    const brief = deliverNudge("Four hours in Cursor.", idle);
    const text = brief.kind === "speak" ? brief.brief : "";
    expect(text).toMatch(/Two short sentences at most/u);
    expect(text).toMatch(/No question/u);
    expect(text).toMatch(/no offer to do something about it/u);
  });

  it("forbids reusing the phrasing it used last time", () => {
    // The owner's hard constraint: "I hate the idea of hardcoded sayings
    // because then she's gonna say the same thing every fucking time." Nothing
    // here is selectable, and this line is what stops her converging on one
    // favourite formulation of her own.
    const brief = deliverNudge("Four hours in Cursor.", idle);
    const text = brief.kind === "speak" ? brief.brief : "";
    expect(text).toMatch(/Do not phrase this the way you phrased the last/u);
  });

  it("lets her say nothing when the moment does not earn a remark", () => {
    const brief = deliverNudge("Four hours in Cursor.", idle);
    const text = brief.kind === "speak" ? brief.brief : "";
    expect(text).toMatch(/it was not worth saying and you say nothing/u);
  });

  it("queues the nudge when she is mid-sentence instead of destroying it", () => {
    // A proactive line delivered over the top of him is not presence, it is a
    // notification — and that is still true. What changed is the remedy.
    //
    // This used to drop it, which was right when the old speech FLOOR was the
    // alternative: the floor spoke immediately or not at all. The queue that
    // replaced the floor already waits for her to finish and already discards a
    // line whose moment has passed, so dropping here only threw away an
    // occasion the Rust side had ALREADY marked spent — `care_nudge_now` claims
    // it when it evaluates, and nothing re-offers it. The observation was made,
    // recorded as delivered, and never said.
    //
    // It is now queued with `NUDGE_FRESHNESS_MS`, so it is spoken when she
    // stops or discarded if its moment has genuinely passed.
    const delivered = deliverNudge("Four hours in Cursor.", { voiceOpen: true, busy: true });
    expect(delivered.kind).toBe("speak");
    expect(NUDGE_FRESHNESS_MS).toBeGreaterThan(60_000);
    expect(NUDGE_FRESHNESS_MS).toBeLessThan(15 * 60_000);
  });

  it("drops it rather than queueing when there is no voice", () => {
    // Deliberately not queued. The observation describes this minute; delivered
    // twenty minutes later it is a remark about a stretch of work that has
    // already ended, which reads as Eevee being confused rather than caring.
    expect(deliverNudge("Four hours in Cursor.", { voiceOpen: false, busy: false })).toEqual({
      kind: "dropped",
      reason: "no-voice",
    });
  });

  it("says nothing at all for an empty sentence", () => {
    expect(deliverNudge("   ", idle).kind).toBe("dropped");
  });
});

describe("the cost of a dropped nudge", () => {
  it("is why the runtime must not evaluate one it cannot deliver", () => {
    // Documenting the contract this module depends on, because the bug it
    // guards against is invisible from here: evaluating a nudge in Rust CLAIMS
    // its occasion in the database before the sentence is returned. A nudge
    // dropped at this layer is therefore spent — never said, and blocking the
    // next one for ninety minutes.
    //
    // The runtime now refuses to ask unless a voice surface is open
    // (VOICE_SURFACE_OPEN in apps/desktop/src/lib.rs). If that gate is ever
    // removed, "no-voice" below stops being a rare safety net and becomes the
    // path that silently eats every nudge Eevee would ever have spoken.
    expect(deliverNudge("Four hours in Cursor.", { voiceOpen: false, busy: false })).toEqual({
      kind: "dropped",
      reason: "no-voice",
    });
  });
});
