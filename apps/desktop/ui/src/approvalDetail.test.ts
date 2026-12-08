import { describe, expect, it } from "vitest";
import { isVerbatim, patchLines } from "./approvalDetail";
import type { ApprovalDetailSection } from "./types";

describe("approval detail rendering", () => {
  it("keeps a patch as one line per line, marked by what it does", () => {
    const lines = patchLines("-let timeout = 30;\n+let timeout = 90;");

    expect(lines).toEqual([
      { text: "-let timeout = 30;", role: "removed" },
      { text: "+let timeout = 90;", role: "added" },
    ]);
  });

  // The failure this guards against is the quiet one: a patch flattened into a
  // single run-on line still looks like an approval card, so the owner approves
  // it without having seen the change.
  it("does not collapse a multi-line change into one line", () => {
    const body = "-old one\n-old two\n+new one\n+new two\n+new three";

    expect(patchLines(body)).toHaveLength(5);
    expect(patchLines(body).filter((line) => line.role === "added")).toHaveLength(3);
  });

  it("keeps blank lines inside a patch but not the trailing newline", () => {
    // A blank line between two hunks is content; the trailing newline is not,
    // and rendering it would add an empty row to every patch.
    expect(patchLines("+first\n\n+third\n").map((line) => line.text)).toEqual([
      "+first",
      "",
      "+third",
    ]);
    expect(patchLines("").map((line) => line.text)).toEqual([""]);
  });

  it("treats an elision marker as context rather than as a change", () => {
    const [marker] = patchLines("… 40 more line(s) …");

    expect(marker.role).toBe("context");
  });

  it("shows commands and patches verbatim, and lets prose wrap", () => {
    const section = (kind: ApprovalDetailSection["kind"]): ApprovalDetailSection => ({
      heading: "Block",
      kind,
      body: "body",
    });

    // A command that soft-wraps mid-flag reads as a different command.
    expect(isVerbatim(section("command"))).toBe(true);
    expect(isVerbatim(section("diff"))).toBe(true);
    expect(isVerbatim(section("plain"))).toBe(false);
  });
});
