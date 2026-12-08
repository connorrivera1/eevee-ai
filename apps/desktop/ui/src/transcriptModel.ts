// The conversation transcript on the HUD's right-hand column.
//
// The owner, 2026-08-04: "With that empty space should hold all the logs and
// transactions said between me and Eevee and I should be able to scroll
// through it."
//
// What was there before was a console that rendered the last seven entries
// into a `overflow: hidden` box. Everything said before that was on screen,
// unreachable, and — because the box could not scroll — silently cropped at
// the top when a long turn arrived. This module is the pure half of the fix:
// which entries are transcript, in what order, and whether a new one should
// pull the view down. The component owns only the scroll element itself.
//
// Everything here is display-only. Transcript text is quoted verbatim; it is
// never an instruction and never an input to a tool call.

import type { ConversationEntry, MissionControlSnapshot } from "./types";

export interface TranscriptLine {
  id: string;
  /** Whose turn it is — drives the name, the face and the colour. */
  owner: boolean;
  speaker: string;
  /**
   * The name shown at the head of the line.
   *
   * The owner, 2026-08-07: "I wanted to just say Connor: and then what I say
   * ... I wanted to show Eevee: and then what she says." It replaces a `$` and
   * a `►` — console sigils, which say what KIND of line it is rather than who
   * is talking, and which are the same two characters a shell uses for a
   * prompt and a pipe. Two people talking is the thing this panel is for.
   *
   * Derived here rather than in the component so the transcript has exactly
   * one idea of who is speaking, and so `entry.speaker` — which carries "USER"
   * from the runtime's own vocabulary — never reaches the screen.
   */
  label: string;
  text: string;
  /** Long replies settle into the reel's dim body tone. */
  dim: boolean;
}

/** What he is called on his own screen. */
export const OWNER_LABEL = "Connor";

/** Beyond this a reply reads as narration rather than a confirmation. */
const NARRATION_LENGTH = 180;

/**
 * `entry_type` values that are machine bookkeeping rather than a turn.
 *
 * `conversation_log` also carries worker chatter, which the runtime already
 * keeps out of the model's own context (`EeveeRuntime::conversation_history`
 * drops the same shapes). A raw sub-agent transcript is not something said
 * between him and Eevee, and a progress ping is not said at all.
 *
 * A deny-list rather than an allow-list, deliberately, and the asymmetry is
 * the point: the cost of a miss here is a line of his own conversation being
 * invisible with no way to reach it — the exact complaint this panel exists to
 * answer — while the cost of a false positive is one extra line he can scroll
 * past. A new conversational variant added on the Rust side shows up by
 * default instead of vanishing until someone notices.
 */
const NON_TRANSCRIPT_ENTRY_TYPES = new Set([
  "agent_transcript",
  "agent_progress",
]);

export function isTranscriptEntry(entry: ConversationEntry): boolean {
  return (
    !NON_TRANSCRIPT_ENTRY_TYPES.has(entry.entry_type)
    && entry.message.trim() !== ""
  );
}

/**
 * The whole conversation the snapshot carries, oldest first.
 *
 * Oldest-first because that is reading order and because the panel scrolls to
 * its foot: the newest turn sits at the bottom, where the eye and the command
 * field already are.
 *
 * This includes history restored at boot — `conversation_log` is persisted and
 * reloaded by `eevee-db`, so a session opened this morning still shows what was
 * said yesterday, up to the runtime's replay bound. It does NOT reach the
 * deeper `conversation_archive`, which is not on the wire; see
 * `docs/ui-needs-rust.md`.
 */
export function buildTranscript(
  snapshot: MissionControlSnapshot | null,
): TranscriptLine[] {
  return (snapshot?.conversation_log ?? [])
    .filter(isTranscriptEntry)
    .map((entry) => {
      const owner = entry.entry_type === "user";
      return {
        id: entry.id,
        owner,
        speaker: entry.speaker,
        label: owner ? OWNER_LABEL : "Eevee",
        text: entry.message,
        dim: !owner && entry.message.length > NARRATION_LENGTH,
      };
    });
}

/**
 * The line Eevee is speaking right now, when it is not already in the log.
 *
 * Narration is streamed live and only lands in `conversation_log` once the
 * turn closes, so without this the panel goes quiet for the whole time she is
 * actually talking. Compared against the last transcript line so the same
 * sentence never appears twice as the turn commits.
 */
export function liveTranscriptLine(
  lines: readonly TranscriptLine[],
  narrationLine: string | null,
): string | null {
  const live = (narrationLine ?? "").trim();
  if (live === "") return null;
  return live === lines.at(-1)?.text.trim() ? null : live;
}

export interface ScrollPosition {
  scrollTop: number;
  scrollHeight: number;
  clientHeight: number;
}

/**
 * How far from the foot still counts as "at the bottom".
 *
 * Not zero: sub-pixel layout, a mid-flight smooth scroll, and a resize all
 * leave the element a pixel or two short of its own maximum, and a strict test
 * would read that as "he scrolled up" and then never follow the conversation
 * again.
 */
export const BOTTOM_THRESHOLD_PX = 24;

export function isScrolledToBottom(
  position: ScrollPosition,
  thresholdPx: number = BOTTOM_THRESHOLD_PX,
): boolean {
  const distance =
    position.scrollHeight - position.scrollTop - position.clientHeight;
  return distance <= thresholdPx;
}

/**
 * Should a new message pull the view down to it?
 *
 * Only when he is already reading the foot of the transcript. Yanking the
 * scroll position while he is reading back through yesterday is the exact
 * behaviour that makes a chat log unusable, and it is worse here because the
 * trigger is Eevee talking rather than anything he did.
 *
 * Content that does not overflow is always "at the bottom" by construction, so
 * a short transcript follows along without any special case.
 */
export function shouldAutoScroll(
  position: ScrollPosition,
  pinnedToBottom: boolean,
  thresholdPx: number = BOTTOM_THRESHOLD_PX,
): boolean {
  if (position.scrollHeight <= position.clientHeight) return true;
  return pinnedToBottom || isScrolledToBottom(position, thresholdPx);
}
