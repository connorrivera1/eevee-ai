import type { ApprovalDetailSection } from "./types";

/** One line of a rendered patch, with the role that decides how it is coloured. */
export interface PatchLine {
  text: string;
  role: "added" | "removed" | "context";
}

/**
 * Split a detail body into lines the approval card can colour.
 *
 * This exists as its own function for one reason: the failure it prevents is
 * invisible. A patch rendered into a `<p>`, or joined with spaces, still *looks*
 * like an approval card — it just silently shows one run-on line instead of the
 * change, and the owner approves it anyway because the card appeared to say
 * something. Keeping the split here means the property "a five-line patch
 * renders as five lines" is a thing a test can hold onto.
 *
 * A trailing newline does not become a blank final line; every other empty line
 * is real content in a patch and is kept.
 */
export function patchLines(body: string): PatchLine[] {
  const lines = body.split("\n");
  if (lines.length > 1 && lines[lines.length - 1] === "") {
    lines.pop();
  }
  return lines.map((text) => ({
    text,
    role: text.startsWith("+")
      ? "added"
      : text.startsWith("-")
        ? "removed"
        : "context",
  }));
}

/**
 * Whether this block must be shown verbatim, character for character.
 *
 * A command that soft-wraps mid-flag reads as a different command, so the card
 * scrolls rather than wraps. Diffs are the same case for the same reason.
 */
export function isVerbatim(section: ApprovalDetailSection): boolean {
  return section.kind === "command" || section.kind === "diff";
}
