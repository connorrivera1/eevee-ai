import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
import { MemorySection } from "./MemorySection";
import {
  DEFAULT_OWNER_MEMORY_SETTINGS,
  memoryConfidenceLabel,
  memoryExpirationLabel,
  orderedOwnerMemories,
  validateMemoryCorrection,
  visibleMemoryContent,
  visibleMemorySource,
  visibleMemorySubject,
} from "./memoryModel";
import type {
  MemoryRecordView,
  OwnerMemorySettings,
} from "./types";

const NOW_UNIX_MS = 20_000;

function memory(
  overrides: Partial<MemoryRecordView> = {},
): MemoryRecordView {
  return {
    id: "memory-1",
    kind: "preference",
    category: "user",
    subject: "Preferred build verification",
    project: "Eevee",
    content: "Run the full UI suite before installing the application.",
    source: "Owner instruction",
    provenance: {
      source_type: "owner",
      basis: "inferred",
      actor_id: "owner",
      observed_at_unix_ms: 10_000,
    },
    sensitivity: "personal",
    lifecycle: "inferred",
    confidence: 875,
    created_at_unix_ms: 10_000,
    updated_at_unix_ms: 15_000,
    last_used_at_unix_ms: null,
    expires_at_unix_ms: 30_000,
    pinned: false,
    revision: 2,
    ...overrides,
  };
}

function renderSection({
  memories = [memory()],
  settings = DEFAULT_OWNER_MEMORY_SETTINGS,
  disabled = false,
}: {
  memories?: MemoryRecordView[];
  settings?: OwnerMemorySettings;
  disabled?: boolean;
} = {}) {
  return renderToStaticMarkup(
    <MemorySection
      memories={memories}
      settings={settings}
      nowUnixMs={NOW_UNIX_MS}
      disabled={disabled}
      onSettingsChange={vi.fn()}
      onMutate={vi.fn()}
    />,
  );
}

describe("MemorySection", () => {
  it("shows provenance, confidence, sensitivity, inference, expiration, and owner controls", () => {
    const html = renderSection();

    expect(html).toContain('aria-label="Owner memory"');
    expect(html).toContain("Preferred build verification");
    expect(html).toContain("Owner instruction");
    expect(html).toContain("87.5%");
    expect(html).toContain("Personal");
    expect(html).toContain("Inferred memory");
    expect(html).toContain("Expiration");
    expect(html).toContain("Confirm");
    expect(html).toContain("Reject");
    expect(html).toContain("Expire");
    expect(html).toContain("Pin");
    expect(html).toContain("Correct");
    expect(html).toContain("Delete");
    expect(html).toContain(
      "Delete removes this memory from future recall.",
    );
    expect(html.match(/role="switch"/g)).toHaveLength(7);
  });

  it("never renders protected subjects, content, projects, or raw sources", () => {
    const protectedMemory = memory({
      subject: "API key sk-live-private",
      project: "Secret launch",
      content: "sk-live-private",
      source: "credential://sk-live-private",
      sensitivity: "secret",
      provenance: {
        source_type: "tool",
        basis: "explicit",
        actor_id: "credential-tool",
        source_reference: "credential://sk-live-private",
        observed_at_unix_ms: 10_000,
      },
    });
    const html = renderSection({ memories: [protectedMemory] });

    expect(html).not.toContain("sk-live-private");
    expect(html).not.toContain("Secret launch");
    expect(html).not.toContain("credential-tool");
    expect(html).toContain("Protected memory");
    expect(html).toContain("Content hidden for protected memory.");
    expect(html).toContain("Tool source (details hidden)");
    expect(visibleMemorySubject(protectedMemory)).toBe("Protected memory");
    expect(visibleMemoryContent(protectedMemory)).not.toContain("sk-live-private");
    expect(visibleMemorySource(protectedMemory)).not.toContain("sk-live-private");
  });

  it("renders a disabled, inspectable state when the owner turns memory off", () => {
    const settings = {
      ...DEFAULT_OWNER_MEMORY_SETTINGS,
      memory_enabled: false,
    };
    const html = renderSection({ settings, disabled: true });

    expect(html).toContain(
      "Memory and recall are disabled. Existing records remain available for owner review and deletion.",
    );
    expect(html).toContain('aria-label="Memory"');
    expect(html).toContain("disabled");
  });

  it("validates inline corrections and exposes honest expiration labels", () => {
    expect(validateMemoryCorrection("", "Owner changed it.")).toBe(
      "Replacement content is required.",
    );
    expect(validateMemoryCorrection("Corrected", "")).toBe(
      "A correction reason is required.",
    );
    expect(validateMemoryCorrection("Corrected", "Owner changed it.")).toBe(
      undefined,
    );
    expect(memoryConfidenceLabel(1_500)).toBe("100%");
    expect(
      memoryExpirationLabel(
        memory({ expires_at_unix_ms: NOW_UNIX_MS }),
        NOW_UNIX_MS,
      ),
    ).toBe("Expiration reached");
  });

  it("keeps pinned review items first and deleted history last", () => {
    const ordered = orderedOwnerMemories([
      memory({
        id: "deleted",
        lifecycle: "deleted",
        updated_at_unix_ms: 100,
      }),
      memory({
        id: "active",
        lifecycle: "active",
        updated_at_unix_ms: 300,
      }),
      memory({
        id: "pinned",
        lifecycle: "confirmed",
        pinned: true,
        updated_at_unix_ms: 200,
      }),
      memory({
        id: "review",
        lifecycle: "candidate",
        updated_at_unix_ms: 150,
      }),
    ]);

    expect(ordered.map((item) => item.id)).toEqual([
      "pinned",
      "review",
      "active",
      "deleted",
    ]);
  });
});
