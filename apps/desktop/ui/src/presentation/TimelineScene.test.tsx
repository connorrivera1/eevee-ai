import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { SpatialSceneContent } from "./SpatialSceneContent";
import type { TimelineEntry, TimelineScene } from "./presentationTypes";

function entry(overrides: Partial<TimelineEntry> = {}): TimelineEntry {
  return {
    id: "schedule-1",
    label: "Morning health check",
    atUnixMs: Date.UTC(2026, 6, 27, 9, 30),
    status: "scheduled",
    requiresApproval: false,
    consequence: "read only",
    claimId: "claim-1",
    ...overrides,
  };
}

function scene(entries: TimelineEntry[]): TimelineScene {
  return {
    id: "scene-schedule-timeline",
    type: "timeline",
    title: "What's scheduled",
    claimIds: entries.map((item) => item.claimId),
    data: { scope: "schedule", timezone: "Europe/Dublin", entries },
  };
}

function render(entries: TimelineEntry[]): string {
  return renderToStaticMarkup(
    <SpatialSceneContent
      scene={scene(entries)}
      claimsById={new Map()}
      evidenceById={new Map()}
      onOpenSupportingView={() => {}}
    />,
  );
}

describe("timeline scene", () => {
  it("renders each scheduled item with its consequence", () => {
    const markup = render([entry()]);

    expect(markup).toContain("Morning health check");
    expect(markup).toContain("read only");
    expect(markup).toContain("Times shown in Europe/Dublin");
  });

  it("marks an unscheduled item instead of inventing a time", () => {
    const markup = render([entry({ atUnixMs: null })]);

    expect(markup).toContain("Unscheduled");
    expect(markup).not.toContain("<time");
  });

  it("carries a machine-readable time for scheduled items", () => {
    const markup = render([entry()]);

    expect(markup).toContain('dateTime="2026-07-27T09:30:00.000Z"');
  });

  it("renders times in the schedule's own timezone, not the viewer's", () => {
    // 09:30 UTC is 10:30 in Dublin (IST, UTC+1) in July. The label must match
    // the "Times shown in Europe/Dublin" footnote regardless of where the
    // owner's machine happens to be.
    const markup = render([entry()]);

    expect(markup).toContain("10:30");
    expect(markup).toContain("Times shown in Europe/Dublin");
  });

  it("says so plainly when the runtime's timezone is unavailable here", () => {
    const markup = renderToStaticMarkup(
      <SpatialSceneContent
        scene={{
          ...scene([entry()]),
          data: {
            scope: "schedule",
            timezone: "Mars/Olympus_Mons",
            entries: [entry()],
          },
        }}
        claimsById={new Map()}
        evidenceById={new Map()}
        onOpenSupportingView={() => {}}
      />,
    );

    expect(markup).toContain("is unavailable here");
  });

  it("calls out items that cannot run without the owner", () => {
    const markup = render([
      entry({ requiresApproval: true, consequence: "external side effect" }),
    ]);

    expect(markup).toContain("Needs you");
    expect(markup).toContain("1 waiting on your approval.");
  });

  it("says plainly when nothing is waiting on the owner", () => {
    const markup = render([entry(), entry({ id: "schedule-2", claimId: "claim-2" })]);

    expect(markup).toContain("none waiting on you.");
    expect(markup).toContain("2 observed items");
  });

  it("styles a blocked entry distinctly", () => {
    const markup = render([entry({ status: "blocked" })]);

    expect(markup).toContain("is-blocked");
  });
});
