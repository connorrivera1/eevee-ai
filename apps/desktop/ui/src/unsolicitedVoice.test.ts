import { describe, expect, it } from "vitest";

import {
  claimUnsolicitedVoice,
  UNSOLICITED_VOICE_GAP_MS,
  UNSOLICITED_VOICE_STORAGE_KEY,
} from "./unsolicitedVoice";

function memoryStorage(initial: Record<string, string> = {}) {
  const values = new Map(Object.entries(initial));
  return {
    getItem: (key: string) => values.get(key) ?? null,
    setItem: (key: string, value: string) => values.set(key, value),
  };
}

describe("claimUnsolicitedVoice", () => {
  it("keeps all unsolicited audio off when the owner mutes it", () => {
    const storage = memoryStorage({ [UNSOLICITED_VOICE_STORAGE_KEY]: "off" });
    expect(claimUnsolicitedVoice({ nowMs: 1_000, storage })).toBe(false);
    expect(claimUnsolicitedVoice({ nowMs: 2_000, urgent: true, storage })).toBe(false);
  });

  it("holds a ten-minute budget across webview reloads", () => {
    const storage = memoryStorage();
    expect(claimUnsolicitedVoice({ nowMs: 1_000, storage })).toBe(true);
    expect(claimUnsolicitedVoice({ nowMs: 2_000, storage })).toBe(false);
    expect(
      claimUnsolicitedVoice({ nowMs: 1_000 + UNSOLICITED_VOICE_GAP_MS, storage }),
    ).toBe(true);
  });

  it("lets an urgent or owner-planned line bypass only the rate limit", () => {
    const storage = memoryStorage();
    expect(claimUnsolicitedVoice({ nowMs: 1_000, storage })).toBe(true);
    expect(claimUnsolicitedVoice({ nowMs: 2_000, urgent: true, storage })).toBe(true);
    expect(
      claimUnsolicitedVoice({ nowMs: 3_000, ownerPlannedSequence: true, storage }),
    ).toBe(true);
  });
});
