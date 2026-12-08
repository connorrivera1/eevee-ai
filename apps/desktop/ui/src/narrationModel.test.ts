import { describe, expect, it } from "vitest";
import {
  SETTLED_NARRATION_TTL_MS,
  VISIBLE_NARRATION_LINES,
  ambientNarration,
  isVerifiedSuccess,
  narrationKindLabel,
  needsOwner,
} from "./narrationModel";
import type { NarrationView } from "./types";

function entry(overrides: Partial<NarrationView> = {}): NarrationView {
  return {
    narration_id: "narration-goal-1",
    goal_id: "goal-1",
    kind: "working",
    line: "I'm reading through the file — Load the report.",
    approval_gated: false,
    evidence_backed: false,
    active: true,
    at_unix_ms: 1_000,
    ...overrides,
  };
}

describe("narrationModel", () => {
  it("puts live work ahead of settled outcomes regardless of recency", () => {
    const feed = ambientNarration(
      [
        entry({
          narration_id: "n-done",
          kind: "completed",
          active: false,
          evidence_backed: true,
          at_unix_ms: 9_000,
        }),
        entry({ narration_id: "n-live", active: true, at_unix_ms: 1_000 }),
      ],
      9_100,
    );

    expect(feed.lines.map((line) => line.narration_id)).toEqual([
      "n-live",
      "n-done",
    ]);
  });

  it("keeps work that needs the owner ahead of settled outcomes", () => {
    const feed = ambientNarration(
      [
        entry({
          narration_id: "n-done",
          kind: "completed",
          active: false,
          at_unix_ms: 9_000,
        }),
        entry({
          narration_id: "n-approval",
          kind: "awaiting_approval",
          active: false,
          approval_gated: true,
          at_unix_ms: 2_000,
        }),
      ],
      9_100,
    );

    expect(feed.lines[0].narration_id).toBe("n-approval");
  });

  it("ages out settled lines but never live or owner-blocking ones", () => {
    const now = 100_000;
    const stale = now - SETTLED_NARRATION_TTL_MS - 1;
    const feed = ambientNarration(
      [
        entry({
          narration_id: "n-stale",
          kind: "completed",
          active: false,
          at_unix_ms: stale,
        }),
        entry({ narration_id: "n-live", active: true, at_unix_ms: stale }),
        entry({
          narration_id: "n-blocked",
          kind: "blocked",
          active: false,
          at_unix_ms: stale,
        }),
      ],
      now,
    );

    expect(feed.lines.map((line) => line.narration_id)).toEqual([
      "n-live",
      "n-blocked",
    ]);
  });

  it("bounds the ambient feed and reports what it withheld", () => {
    const lines = Array.from({ length: VISIBLE_NARRATION_LINES + 3 }, (_, index) =>
      entry({ narration_id: `n-${index}`, at_unix_ms: 1_000 + index }),
    );

    const feed = ambientNarration(lines, 2_000);

    expect(feed.lines).toHaveLength(VISIBLE_NARRATION_LINES);
    expect(feed.hiddenCount).toBe(3);
  });

  it("treats a completion as success only when evidence backs it", () => {
    expect(
      isVerifiedSuccess(
        entry({ kind: "completed", active: false, evidence_backed: true }),
      ),
    ).toBe(true);
    expect(
      isVerifiedSuccess(
        entry({ kind: "completed", active: false, evidence_backed: false }),
      ),
    ).toBe(false);
  });

  it("flags only work the owner has to act on", () => {
    expect(needsOwner(entry({ kind: "awaiting_approval" }))).toBe(true);
    expect(needsOwner(entry({ kind: "blocked" }))).toBe(true);
    expect(needsOwner(entry({ approval_gated: true }))).toBe(true);
    expect(needsOwner(entry({ kind: "working" }))).toBe(false);
    expect(needsOwner(entry({ kind: "completed" }))).toBe(false);
  });

  it("labels every narration kind", () => {
    expect(narrationKindLabel("working")).toBe("WORKING");
    expect(narrationKindLabel("awaiting_approval")).toBe("NEEDS YOU");
    expect(narrationKindLabel("failed")).toBe("STOPPED");
  });
});
