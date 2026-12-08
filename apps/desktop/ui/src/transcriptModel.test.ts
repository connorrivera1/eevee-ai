import { describe, expect, it } from "vitest";
import {
  BOTTOM_THRESHOLD_PX,
  buildTranscript,
  isScrolledToBottom,
  isTranscriptEntry,
  liveTranscriptLine,
  shouldAutoScroll,
  type ScrollPosition,
  type TranscriptLine,
} from "./transcriptModel";
import type { ConversationEntry, MissionControlSnapshot } from "./types";

function entry(
  id: string,
  message: string,
  entry_type = "advisory_response",
  speaker = "eevee",
): ConversationEntry {
  return { id, speaker, message, entry_type };
}

function snapshotWith(log: ConversationEntry[]): MissionControlSnapshot {
  return { conversation_log: log } as unknown as MissionControlSnapshot;
}

function position(over: Partial<ScrollPosition> = {}): ScrollPosition {
  return { scrollTop: 0, scrollHeight: 1000, clientHeight: 300, ...over };
}

describe("buildTranscript", () => {
  it("returns nothing rather than inventing a conversation", () => {
    expect(buildTranscript(null)).toEqual([]);
    expect(buildTranscript(snapshotWith([]))).toEqual([]);
  });

  it("keeps the whole log, oldest first, not just the visible tail", () => {
    // The defect: the console rendered `.slice(-7)`, so everything before that
    // was on screen was unreachable. The panel scrolls now, so it gets it all.
    const log = Array.from({ length: 40 }, (_, index) =>
      entry(`turn-${index}`, `line ${index}`, index % 2 === 0 ? "user" : "advisory_response"),
    );
    const lines = buildTranscript(snapshotWith(log));
    expect(lines).toHaveLength(40);
    expect(lines[0].text).toBe("line 0");
    expect(lines.at(-1)?.text).toBe("line 39");
  });

  it("marks the owner's turns and dims only long replies", () => {
    const lines = buildTranscript(
      snapshotWith([
        entry("t1", "x".repeat(400), "user", "owner"),
        entry("t2", "Opening world news."),
        entry("t3", "y".repeat(400)),
      ]),
    );
    expect(lines[0].owner).toBe(true);
    // His own long message is still his voice, not narration body text.
    expect(lines[0].dim).toBe(false);
    expect(lines[1].dim).toBe(false);
    expect(lines[2].owner).toBe(false);
    expect(lines[2].dim).toBe(true);
  });

  it("drops worker chatter and blank turns but keeps unknown speech", () => {
    expect(isTranscriptEntry(entry("a", "raw worker log", "agent_transcript"))).toBe(false);
    expect(isTranscriptEntry(entry("b", "step 3 of 9", "agent_progress"))).toBe(false);
    expect(isTranscriptEntry(entry("c", "   ", "user"))).toBe(false);
    // Deny-list, not allow-list: a variant this file has never heard of is
    // shown rather than silently swallowed.
    expect(isTranscriptEntry(entry("d", "Something new.", "some_future_type"))).toBe(true);
  });
});

describe("liveTranscriptLine", () => {
  const lines: TranscriptLine[] = [
    { id: "t1", owner: false, speaker: "eevee", label: "Eevee", text: "Already logged.", dim: false },
  ];

  it("shows what she is saying before the turn commits", () => {
    expect(liveTranscriptLine(lines, "Still talking.")).toBe("Still talking.");
  });

  it("does not double the last line as the turn commits", () => {
    expect(liveTranscriptLine(lines, "Already logged.")).toBeNull();
    expect(liveTranscriptLine(lines, "  Already logged.  ")).toBeNull();
  });

  it("treats absent and empty narration alike", () => {
    expect(liveTranscriptLine(lines, null)).toBeNull();
    expect(liveTranscriptLine(lines, "   ")).toBeNull();
  });
});

describe("isScrolledToBottom", () => {
  it("is true at the exact foot", () => {
    expect(isScrolledToBottom(position({ scrollTop: 700 }))).toBe(true);
  });

  it("tolerates the sub-pixel shortfall a real layout leaves", () => {
    expect(isScrolledToBottom(position({ scrollTop: 700 - BOTTOM_THRESHOLD_PX }))).toBe(true);
    expect(isScrolledToBottom(position({ scrollTop: 700 - BOTTOM_THRESHOLD_PX - 1 }))).toBe(
      false,
    );
  });

  it("is false when he has scrolled up to read back", () => {
    expect(isScrolledToBottom(position({ scrollTop: 0 }))).toBe(false);
  });
});

describe("shouldAutoScroll", () => {
  it("follows a new message when he is already at the foot", () => {
    expect(shouldAutoScroll(position({ scrollTop: 700 }), true)).toBe(true);
  });

  it("leaves the view alone while he is reading history", () => {
    // The whole point: Eevee talking must not yank him away from yesterday.
    expect(shouldAutoScroll(position({ scrollTop: 0 }), false)).toBe(false);
    expect(shouldAutoScroll(position({ scrollTop: 120 }), false)).toBe(false);
  });

  it("re-follows once he scrolls back down to the foot", () => {
    // Pinned is stale-false here; the live measurement is what decides.
    expect(shouldAutoScroll(position({ scrollTop: 700 }), false)).toBe(true);
  });

  it("always follows when the transcript does not overflow", () => {
    const short = position({ scrollHeight: 200, clientHeight: 300, scrollTop: 0 });
    expect(shouldAutoScroll(short, false)).toBe(true);
  });
});
