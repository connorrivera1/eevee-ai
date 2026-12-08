import { describe, expect, it, vi } from "vitest";
import {
  beginAmbientConsent,
  readAmbientConsent,
  withdrawAmbientConsent,
} from "./ambientConsent";

describe("ambient consent bridge", () => {
  it("reads only the bounded consent state", async () => {
    const invoke = vi.fn().mockResolvedValue({
      other_people_consent_active: true,
      other_people_consent_until_ms: 1_800_000,
    });

    await expect(readAmbientConsent(invoke)).resolves.toEqual({
      active: true,
      expiresAtUnixMs: 1_800_000,
    });
    expect(invoke).toHaveBeenCalledWith("ambient_voice_snapshot");
  });

  it("starts a bounded session with both explicit confirmations", async () => {
    const invoke = vi.fn().mockResolvedValue({
      active: true,
      expires_at_ms: 3_600_000,
      discarded_records: 0,
      microphone_started: false,
    });

    await expect(beginAmbientConsent(invoke, 30 * 60_000)).resolves.toEqual({
      active: true,
      expiresAtUnixMs: 3_600_000,
    });
    expect(invoke).toHaveBeenCalledWith(
      "begin_ambient_other_people_consent",
      {
        durationMs: 30 * 60_000,
        ownerConfirmed: true,
        otherPeopleConfirmed: true,
      },
    );
  });

  it("rejects invalid duration and any receipt claiming microphone startup", async () => {
    const invalidDurationInvoke = vi.fn();
    await expect(beginAmbientConsent(invalidDurationInvoke, 0)).rejects.toThrow(
      "between 1 minute and 2 hours",
    );
    expect(invalidDurationInvoke).not.toHaveBeenCalled();

    const crossedBoundaryInvoke = vi.fn().mockResolvedValue({
      active: true,
      expires_at_ms: 3_600_000,
      discarded_records: 0,
      microphone_started: true,
    });
    await expect(
      beginAmbientConsent(crossedBoundaryInvoke, 30 * 60_000),
    ).rejects.toThrow("microphone boundary");

    const inconsistentSnapshotInvoke = vi.fn().mockResolvedValue({
      other_people_consent_active: false,
      other_people_consent_until_ms: 3_600_000,
    });
    await expect(readAmbientConsent(inconsistentSnapshotInvoke)).rejects.toThrow(
      "retained an expiry",
    );
  });

  it("withdraws consent through the dedicated discard command", async () => {
    const invoke = vi.fn().mockResolvedValue({
      active: false,
      expires_at_ms: null,
      discarded_records: 4,
      microphone_started: false,
    });

    await expect(withdrawAmbientConsent(invoke)).resolves.toEqual({
      active: false,
      expiresAtUnixMs: null,
    });
    expect(invoke).toHaveBeenCalledWith(
      "withdraw_ambient_other_people_consent",
    );
  });
});
