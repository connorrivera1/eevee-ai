import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { NarrationFeed } from "./NarrationFeed";
import type { NarrationView } from "./types";

function entry(overrides: Partial<NarrationView> = {}): NarrationView {
  return {
    narration_id: "narration-goal-1",
    goal_id: "goal-1",
    kind: "working",
    line: "I'm bringing up the application — Open the analytics dashboard.",
    approval_gated: false,
    evidence_backed: false,
    active: true,
    at_unix_ms: 1_000,
    ...overrides,
  };
}

describe("NarrationFeed", () => {
  it("renders nothing when there is no work to narrate", () => {
    expect(renderToStaticMarkup(<NarrationFeed narration={[]} nowMs={1_000} />)).toBe(
      "",
    );
  });

  it("shows the first-person line for live work", () => {
    const markup = renderToStaticMarkup(
      <NarrationFeed narration={[entry()]} nowMs={1_100} />,
    );

    expect(markup).toContain(
      "I&#x27;m bringing up the application — Open the analytics dashboard.",
    );
    expect(markup).toContain("WORKING");
    expect(markup).toContain("is-active");
  });

  it("announces politely so narration never steals focus", () => {
    const markup = renderToStaticMarkup(
      <NarrationFeed narration={[entry()]} nowMs={1_100} />,
    );

    expect(markup).toContain('aria-live="polite"');
    expect(markup).toContain('aria-label="What Eevee is doing"');
  });

  it("marks an unverified completion instead of presenting it as success", () => {
    const markup = renderToStaticMarkup(
      <NarrationFeed
        narration={[
          entry({
            kind: "completed",
            active: false,
            evidence_backed: false,
            line: "I've stopped here, but I have no verified evidence it worked.",
          }),
        ]}
        nowMs={1_100}
      />,
    );

    expect(markup).toContain("unverified");
    expect(markup).not.toContain("is-verified");
  });

  it("marks an evidence-backed completion as verified", () => {
    const markup = renderToStaticMarkup(
      <NarrationFeed
        narration={[
          entry({
            kind: "completed",
            active: false,
            evidence_backed: true,
            line: "That's done — Check the runtime is healthy.",
          }),
        ]}
        nowMs={1_100}
      />,
    );

    expect(markup).toContain("is-verified");
    expect(markup).not.toContain(">unverified<");
  });

  it("emphasises work that is waiting on the owner", () => {
    const markup = renderToStaticMarkup(
      <NarrationFeed
        narration={[
          entry({
            kind: "awaiting_approval",
            active: false,
            approval_gated: true,
            line: "I need your go-ahead before I continue — Publish the short.",
          }),
        ]}
        nowMs={1_100}
      />,
    );

    expect(markup).toContain("needs-owner");
    expect(markup).toContain("NEEDS YOU");
  });
});
