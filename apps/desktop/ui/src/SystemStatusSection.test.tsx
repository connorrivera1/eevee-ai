import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { SystemStatusSection } from "./SystemStatusSection";
import {
  orderedSubsystems,
  subsystemReason,
  systemStatusHeadline,
} from "./systemStatusModel";
import type { SubsystemStatusView, SystemStatusView } from "./types";

function subsystem(
  overrides: Partial<SubsystemStatusView> = {},
): SubsystemStatusView {
  return {
    id: "runtime",
    name: "Runtime",
    kind: "runtime",
    availability: { state: "healthy" },
    ...overrides,
  };
}

function status(
  subsystems: SubsystemStatusView[],
  counts: Partial<SystemStatusView> = {},
): SystemStatusView {
  return {
    subsystems,
    healthy_count: subsystems.filter((s) => s.availability.state === "healthy")
      .length,
    attention_count: subsystems.filter(
      (s) =>
        s.availability.state === "degraded" || s.availability.state === "offline",
    ).length,
    not_integrated_count: subsystems.filter(
      (s) => s.availability.state === "not_integrated",
    ).length,
    unknown_count: subsystems.filter((s) => s.availability.state === "unknown")
      .length,
    ...counts,
  };
}

describe("SystemStatusSection", () => {
  it("leads with what needs the owner", () => {
    const ordered = orderedSubsystems([
      subsystem({ id: "a", name: "Alpha" }),
      subsystem({
        id: "b",
        name: "Bravo",
        availability: { state: "not_integrated", reason: "none" },
      }),
      subsystem({
        id: "c",
        name: "Charlie",
        availability: { state: "offline", reason: "down" },
      }),
      subsystem({
        id: "d",
        name: "Delta",
        availability: { state: "unknown", reason: "unreported" },
      }),
    ]);

    expect(ordered.map((entry) => entry.id)).toEqual(["c", "d", "b", "a"]);
  });

  it("shows a missing subsystem with its reason instead of hiding it", () => {
    const markup = renderToStaticMarkup(
      <SystemStatusSection
        status={status([
          subsystem({
            id: "calendar",
            name: "Calendar",
            kind: "data_source",
            availability: {
              state: "not_integrated",
              reason: "No calendar source is authorized or implemented",
            },
          }),
        ])}
      />,
    );

    expect(markup).toContain("Calendar");
    expect(markup).toContain("Not integrated");
    expect(markup).toContain("No calendar source is authorized or implemented");
  });

  it("never renders an unreported subsystem as healthy", () => {
    const markup = renderToStaticMarkup(
      <SystemStatusSection
        status={status([
          subsystem({
            id: "voice.elevenlabs",
            name: "Voice",
            kind: "voice",
            availability: {
              state: "unknown",
              reason: "The desktop shell has not reported voice readiness",
            },
          }),
        ])}
      />,
    );

    expect(markup).toContain("Unreported");
    expect(markup).toContain("is-unknown");
    expect(markup).not.toContain("Healthy");
  });

  it("says so when the runtime published no projection at all", () => {
    const markup = renderToStaticMarkup(<SystemStatusSection status={undefined} />);

    expect(markup).toContain("has not published a system status projection");
    expect(markup).toContain("Unavailable");
  });

  it("summarises attention before unreported before healthy", () => {
    expect(
      systemStatusHeadline(
        status([], { attention_count: 2, unknown_count: 1, healthy_count: 5 }),
      ),
    ).toBe("2 need attention");
    expect(
      systemStatusHeadline(
        status([], { attention_count: 0, unknown_count: 1, healthy_count: 5 }),
      ),
    ).toBe("1 unreported");
    expect(
      systemStatusHeadline(
        status([], { attention_count: 0, unknown_count: 0, healthy_count: 5 }),
      ),
    ).toBe("5 healthy");
  });

  it("gives a healthy subsystem no reason line to explain away", () => {
    expect(subsystemReason({ state: "healthy" })).toBeNull();
    expect(subsystemReason({ state: "degraded", reason: "slow" })).toBe("slow");
  });
});
