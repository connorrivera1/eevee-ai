// Fixture builder for the Memory room's tests and the dev preview flow ONLY.
// Same contract as `missionControlFixture`: every value is obviously
// fictional, every timestamp derives from the fixture epoch, and nothing here
// may ever ship as a default or stand in for live data in a real render path.
import { DEFAULT_OWNER_MEMORY_SETTINGS } from "./memoryModel";
import type { MemoryRecordView, OwnerMemorySettings } from "./types";

export const FIXTURE_NOW_UNIX_MS = 1_750_000_000_000;

export interface MemoryRoomFixture {
  records: MemoryRecordView[];
  settings: OwnerMemorySettings;
}

function buildRecords(now: number): MemoryRecordView[] {
  return [
    {
      id: "fixture-mem-preference",
      kind: "preference",
      category: "user",
      subject: "Fixture: paper livery preference",
      project: null,
      content:
        "Fixture: he prefers the paper livery with the blue accent over any dark chrome.",
      source: "Owner said so in conversation",
      provenance: {
        source_type: "owner",
        basis: "explicit",
        actor_id: "owner",
        source_reference: "fixture-conversation-1",
        observed_at_unix_ms: now - 86_400_000,
      },
      sensitivity: "personal",
      lifecycle: "confirmed",
      confidence: 940,
      created_at_unix_ms: now - 86_400_000,
      updated_at_unix_ms: now - 3_600_000,
      last_used_at_unix_ms: now - 1_800_000,
      expires_at_unix_ms: null,
      pinned: true,
      revision: 2,
    },
    {
      id: "fixture-mem-fact",
      kind: "fact",
      category: "user",
      subject: "Fixture: desk orientation",
      project: null,
      content: "Fixture: his desk faces the east window.",
      source: "Owner said so in conversation",
      provenance: {
        source_type: "owner",
        basis: "explicit",
        actor_id: "owner",
        source_reference: null,
        observed_at_unix_ms: now - 172_800_000,
      },
      sensitivity: "personal",
      lifecycle: "active",
      confidence: 880,
      created_at_unix_ms: now - 172_800_000,
      updated_at_unix_ms: now - 7_200_000,
      last_used_at_unix_ms: null,
      expires_at_unix_ms: null,
      pinned: false,
      revision: 1,
    },
    {
      id: "fixture-mem-routine",
      kind: "routine",
      category: "operational",
      subject: "Fixture: morning brief hour",
      project: null,
      content: "Fixture: the morning brief assembles at seven each weekday.",
      source: "Runtime schedule observation",
      provenance: {
        source_type: "runtime",
        basis: "inferred",
        actor_id: "eevee-runtime",
        source_reference: null,
        observed_at_unix_ms: now - 259_200_000,
      },
      sensitivity: "public",
      lifecycle: "inferred",
      confidence: 610,
      created_at_unix_ms: now - 259_200_000,
      updated_at_unix_ms: now - 10_800_000,
      last_used_at_unix_ms: null,
      expires_at_unix_ms: null,
      pinned: false,
      revision: 1,
    },
    {
      // Secret sensitivity: the room must show the protected placeholders,
      // never this content — and the filter must not be able to find it.
      id: "fixture-mem-tool",
      kind: "tool_state",
      category: "operational",
      subject: "Fixture: vault location",
      project: null,
      content: "Fixture: the fixture vault sits behind the third drawer.",
      source: "Fixture keeper",
      provenance: {
        source_type: "tool",
        basis: "explicit",
        actor_id: "fixture-tool",
        source_reference: null,
        observed_at_unix_ms: now - 345_600_000,
      },
      sensitivity: "secret",
      lifecycle: "active",
      confidence: 990,
      created_at_unix_ms: now - 345_600_000,
      updated_at_unix_ms: now - 14_400_000,
      last_used_at_unix_ms: null,
      expires_at_unix_ms: now + 604_800_000,
      pinned: false,
      revision: 3,
    },
    {
      id: "fixture-mem-decision",
      kind: "decision",
      category: "analytical",
      subject: "Fixture: quarterly rebalance",
      project: "fixture-index",
      content:
        "Fixture: the fixture index rebalances on the first Monday of each quarter.",
      source: "Analysis run",
      provenance: {
        source_type: "runtime",
        basis: "inferred",
        actor_id: "eevee-runtime",
        source_reference: null,
        observed_at_unix_ms: now - 432_000_000,
      },
      sensitivity: "public",
      lifecycle: "observed",
      confidence: 720,
      created_at_unix_ms: now - 432_000_000,
      updated_at_unix_ms: now - 18_000_000,
      last_used_at_unix_ms: null,
      expires_at_unix_ms: null,
      pinned: false,
      revision: 1,
    },
    {
      id: "fixture-mem-conversation",
      kind: "conversation",
      category: "interaction",
      subject: "Fixture: quieter evenings",
      project: null,
      content: "Fixture: he asked for fewer pings after dusk.",
      source: "Owner said so in conversation",
      provenance: {
        source_type: "owner",
        basis: "explicit",
        actor_id: "owner",
        source_reference: "fixture-conversation-2",
        observed_at_unix_ms: now - 21_600_000,
      },
      sensitivity: "personal",
      lifecycle: "active",
      confidence: 900,
      created_at_unix_ms: now - 21_600_000,
      updated_at_unix_ms: now - 21_600_000,
      last_used_at_unix_ms: null,
      expires_at_unix_ms: null,
      pinned: false,
      revision: 1,
    },
  ];
}

export function buildMemoryRoomFixture(
  overrides: Partial<MemoryRoomFixture> = {},
): MemoryRoomFixture {
  return {
    records: buildRecords(FIXTURE_NOW_UNIX_MS),
    settings: { ...DEFAULT_OWNER_MEMORY_SETTINGS },
    ...overrides,
  };
}
