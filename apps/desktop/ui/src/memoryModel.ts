import type {
  MemoryRecordView,
  MemorySensitivity,
  OwnerMemorySettings,
} from "./types";

export type MemoryMutationAction =
  | "confirm"
  | "reject"
  | "expire"
  | "delete"
  | "pin"
  | "unpin"
  | "correct";

export const DEFAULT_OWNER_MEMORY_SETTINGS: OwnerMemorySettings = {
  memory_enabled: true,
  learning_enabled: true,
  allow_sensitive_storage: false,
  allow_sensitive_recall: false,
  allow_external_recall: false,
  allow_agent_recall: true,
  allow_provider_recall: false,
};

const protectedSensitivities = new Set<MemorySensitivity>([
  "secret",
  "high_risk",
]);

export function memoryWireLabel(value: string): string {
  return value
    .split("_")
    .filter(Boolean)
    .map((part) => part[0]?.toUpperCase() + part.slice(1))
    .join(" ");
}

export function isProtectedMemory(memory: MemoryRecordView): boolean {
  return protectedSensitivities.has(memory.sensitivity);
}

export function visibleMemorySubject(memory: MemoryRecordView): string {
  return isProtectedMemory(memory) ? "Protected memory" : memory.subject;
}

export function visibleMemoryContent(memory: MemoryRecordView): string {
  return isProtectedMemory(memory)
    ? "Content hidden for protected memory."
    : memory.content;
}

export function visibleMemorySource(memory: MemoryRecordView): string {
  return isProtectedMemory(memory)
    ? `${memoryWireLabel(memory.provenance.source_type)} source (details hidden)`
    : memory.source;
}

export function memoryConfidenceLabel(confidence: number): string {
  const bounded = Math.min(1000, Math.max(0, Math.round(confidence)));
  const percent = bounded / 10;
  return `${Number.isInteger(percent) ? percent.toFixed(0) : percent.toFixed(1)}%`;
}

export function isInferredMemory(memory: MemoryRecordView): boolean {
  return (
    memory.provenance.basis === "inferred" ||
    memory.lifecycle === "inferred"
  );
}

export function memoryExpirationLabel(
  memory: MemoryRecordView,
  nowUnixMs: number,
): string {
  if (memory.lifecycle === "expired") return "Expired";
  if (!memory.expires_at_unix_ms) return "No expiration";
  if (memory.expires_at_unix_ms <= nowUnixMs) return "Expiration reached";
  return `Expires ${new Date(memory.expires_at_unix_ms).toLocaleString()}`;
}

function lifecyclePriority(memory: MemoryRecordView): number {
  switch (memory.lifecycle) {
    case "candidate":
    case "inferred":
    case "proposed":
      return 0;
    case "observed":
      return 1;
    case "confirmed":
    case "active":
      return 2;
    case "stale":
      return 3;
    case "expired":
    case "rejected":
      return 4;
    case "deleted":
      return 5;
  }
}

export function orderedOwnerMemories(
  memories: readonly MemoryRecordView[],
): MemoryRecordView[] {
  return [...memories].sort(
    (left, right) =>
      Number(right.pinned) - Number(left.pinned) ||
      lifecyclePriority(left) - lifecyclePriority(right) ||
      right.updated_at_unix_ms - left.updated_at_unix_ms ||
      left.id.localeCompare(right.id),
  );
}

export function validateMemoryCorrection(
  content: string,
  reason: string,
): string | undefined {
  if (!content.trim()) return "Replacement content is required.";
  if (!reason.trim()) return "A correction reason is required.";
  return undefined;
}

export function mutationActionLabel(action: MemoryMutationAction): string {
  return action === "unpin" ? "Unpin" : memoryWireLabel(action);
}
