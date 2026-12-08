import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
import MemoryRoomSurface, {
  filterMemoryRoomRecords,
} from "./MemoryRoomSurface";
import {
  buildMemoryRoomFixture,
  FIXTURE_NOW_UNIX_MS,
} from "./memoryRoomFixture";

function render(fixture = buildMemoryRoomFixture()): string {
  return renderToStaticMarkup(
    <MemoryRoomSurface
      records={fixture.records}
      settings={fixture.settings}
      entering={false}
      formatClock={vi.fn((unixMs: number) => `clock:${unixMs}`)}
      onExit={vi.fn()}
    />,
  );
}

describe("MemoryRoomSurface", () => {
  it("groups the records by category with kind labels, clocks and provenance", () => {
    const html = render();

    expect(html).toContain('aria-label="Memory"');
    expect(html).toContain('aria-label="User memory"');
    expect(html).toContain('aria-label="Operational memory"');
    expect(html).toContain('aria-label="Analytical memory"');
    expect(html).toContain('aria-label="Interaction memory"');
    expect(html).toContain("Preference");
    expect(html).toContain("Routine");
    expect(html).toContain("Decision");
    expect(html).toContain("Conversation");
    expect(html).toContain(
      "Fixture: he prefers the paper livery with the blue accent over any dark chrome.",
    );
    // Timestamps go through the formatClock prop, never a local formatter.
    expect(html).toContain(`clock:${FIXTURE_NOW_UNIX_MS - 3_600_000}`);
    expect(html).toContain(`clock:${FIXTURE_NOW_UNIX_MS - 86_400_000}`);
    // Provenance is rendered so the record can be audited.
    expect(html).toContain("Owner said so in conversation");
    expect(html).toContain("Explicit");
    expect(html).toContain("eevee-runtime");
    // A secret record shows only the protected placeholders.
    expect(html).toContain("Protected memory");
    expect(html).toContain("Content hidden for protected memory.");
    expect(html).not.toContain("third drawer");
    expect(html).not.toContain("vault location");
  });

  it("states the held count from the records it was given", () => {
    const fixture = buildMemoryRoomFixture();
    expect(render(fixture)).toContain("6 records held");
    expect(
      render(buildMemoryRoomFixture({ records: [fixture.records[0]] })),
    ).toContain("1 record held");
  });

  it("renders the honest empty state when she holds nothing", () => {
    const html = render(buildMemoryRoomFixture({ records: [] }));

    expect(html).toContain("She holds no records yet.");
    expect(html).toContain("0 records held");
    // The rail and the exit control still stand in an empty room.
    expect(html).toContain("Standing facts");
    expect(html).toContain("[ &gt; exit ]");
  });

  it("states the standing facts read-only from the settings snapshot", () => {
    const html = render();

    expect(html).toContain("Standing facts");
    expect(html).toContain("Memory Enabled");
    expect(html).toContain("Learning Enabled");
    expect(html).toContain("Allow Sensitive Storage");
    expect(html).toContain("Allow Provider Recall");
    // Defaults carry both states, so both honest values appear.
    expect(html).toContain(">on</span>");
    expect(html).toContain(">off</span>");
    expect(html).toContain("asking her");
    // Read-only facts: no switch chrome anywhere in the room.
    expect(html).not.toContain('type="checkbox"');
    expect(html).not.toContain('role="switch"');

    const allOff = render(
      buildMemoryRoomFixture({
        settings: {
          memory_enabled: false,
          learning_enabled: false,
          allow_sensitive_storage: false,
          allow_sensitive_recall: false,
          allow_external_recall: false,
          allow_agent_recall: false,
          allow_provider_recall: false,
        },
      }),
    );
    expect(allOff).not.toContain(">on</span>");
  });

  it("renders its own exit control", () => {
    const html = render();

    expect(html).toContain("[ &gt; exit ]");
    expect(html).toContain('class="memory-room-exit"');
  });

  it("filters title and body text case-insensitively as a pure function", () => {
    const { records } = buildMemoryRoomFixture();

    expect(filterMemoryRoomRecords(records, "")).toHaveLength(6);
    expect(
      filterMemoryRoomRecords(records, "PAPER LIVERY").map((r) => r.id),
    ).toEqual(["fixture-mem-preference"]);
    expect(
      filterMemoryRoomRecords(records, "desk orient").map((r) => r.id),
    ).toEqual(["fixture-mem-fact"]);
    expect(filterMemoryRoomRecords(records, "zebra")).toEqual([]);
    // A protected record is findable only by its visible placeholder text,
    // never by the content the room refuses to display.
    expect(filterMemoryRoomRecords(records, "third drawer")).toEqual([]);
    expect(
      filterMemoryRoomRecords(records, "protected memory").map((r) => r.id),
    ).toEqual(["fixture-mem-tool"]);
  });
});
