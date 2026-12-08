import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { TrailSection } from "./TrailSection";
import type { Trail, TrailEntry } from "./trailModel";

const NOW = 1_800_000_000_000;
const HOUR = 3_600_000;

function entry(overrides: Partial<TrailEntry> = {}): TrailEntry {
  return {
    id: "audit-1",
    at_unix_ms: NOW - HOUR,
    kind: "machine",
    actor: "Eevee",
    headline: "list processes",
    outcome: "succeeded",
    significance: "consequential",
    repeated: 1,
    earliest_at_unix_ms: NOW - HOUR,
    ...overrides,
  };
}

function trail(entries: TrailEntry[], overrides: Partial<Trail> = {}): Trail {
  return {
    entries,
    routine_withheld: 0,
    total_recorded: entries.length,
    ...overrides,
  };
}

function markup(props: Partial<Parameters<typeof TrailSection>[0]> = {}): string {
  return renderToStaticMarkup(
    <TrailSection
      trail={trail([entry()])}
      routine={false}
      onToggleRoutine={() => {}}
      nowUnixMs={NOW}
      {...props}
    />,
  );
}

describe("TrailSection", () => {
  it("shows what Eevee did, with the time and the detail", () => {
    const html = markup({
      trail: trail([entry({ detail: '{"sort_by":"cpu"}' })]),
    });
    expect(html).toContain("list processes");
    expect(html).toContain("sort_by");
    expect(html).toContain(">1h<");
  });

  it("marks a refusal so the eye lands on it", () => {
    const html = markup({
      trail: trail([entry({ outcome: "refused", headline: "Refused: write file" })]),
    });
    expect(html).toContain("trail-entry refused");
    expect(html).toContain("Refused: write file");
    expect(html).toContain("refused");
  });

  it("does not badge the things that worked", () => {
    // A column of SUCCEEDED badges trains the eye to skip the column where
    // REFUSED lives.
    expect(markup()).not.toContain("succeeded<");
  });

  it("says the read failed rather than rendering an empty list", () => {
    // "She did nothing" and "nobody knows" are different claims, and only one
    // is true when the query throws.
    const html = markup({ trail: trail([]), failure: "database is locked" });
    expect(html).toContain("Could not read the trail");
    expect(html).toContain("database is locked");
    expect(html).not.toContain("Nothing recorded");
  });

  it("names the depth of the trail even when the page is short", () => {
    const html = markup({
      trail: trail([entry()], { total_recorded: 1_847, routine_withheld: 143 }),
    });
    expect(html).toContain("1 of 1847");
    expect(html).toContain("143 routine");
  });

  it("renders a collapsed run with the span it covered", () => {
    const html = markup({
      trail: trail([
        entry({
          headline: "Runtime started",
          kind: "session",
          repeated: 9,
          at_unix_ms: NOW,
          earliest_at_unix_ms: NOW - 3 * HOUR,
        }),
      ]),
    });
    expect(html).toContain("×9 over 3h");
  });

  it("offers the routine entries rather than pretending they do not exist", () => {
    expect(markup({ routine: false })).toContain("show routine");
    expect(markup({ routine: true })).toContain("hide routine");
    expect(markup({ routine: true })).toContain('aria-pressed="true"');
  });

  it("dims routine rows so the consequential ones still read first", () => {
    const html = markup({
      trail: trail([entry({ significance: "routine", id: "r-1" })]),
    });
    expect(html).toContain("trail-entry succeeded routine");
  });

  it("explains an empty page without claiming the log is empty", () => {
    const html = markup({
      trail: trail([], { total_recorded: 400, routine_withheld: 12 }),
    });
    expect(html).toContain("Nothing of consequence");
    expect(html).toContain("12 routine entries hidden");
  });
});
