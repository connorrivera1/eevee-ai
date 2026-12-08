export interface AmbientConsentStatus {
  active: boolean;
  expiresAtUnixMs: number | null;
}

type Invoke = <T>(
  command: string,
  args?: Record<string, unknown>,
) => Promise<T>;

interface AmbientVoiceSnapshotWire {
  other_people_consent_active: boolean;
  other_people_consent_until_ms: number | null;
}

interface AmbientConsentReceiptWire {
  active: boolean;
  expires_at_ms: number | null;
  microphone_started: boolean;
}

const MIN_DURATION_MS = 60_000;
const MAX_DURATION_MS = 2 * 60 * 60 * 1_000;

function validTimestamp(value: unknown): value is number {
  return Number.isSafeInteger(value) && Number(value) > 0;
}

function statusFromWire(
  active: unknown,
  expiresAtUnixMs: unknown,
): AmbientConsentStatus {
  if (typeof active !== "boolean") {
    throw new Error("Room-context status was invalid.");
  }
  if (expiresAtUnixMs !== null && !validTimestamp(expiresAtUnixMs)) {
    throw new Error("Room-context expiry was invalid.");
  }
  if (active && expiresAtUnixMs === null) {
    throw new Error("Room-context status had no expiry.");
  }
  if (!active && expiresAtUnixMs !== null) {
    throw new Error("Inactive room-context status retained an expiry.");
  }
  return {
    active,
    expiresAtUnixMs: expiresAtUnixMs as number | null,
  };
}

function statusFromReceipt(
  receipt: AmbientConsentReceiptWire,
  expectedActive: boolean,
): AmbientConsentStatus {
  // This control grants retention consent only. Treat any receipt claiming it
  // started a microphone as a contract failure instead of normalizing it.
  if (receipt.microphone_started !== false || receipt.active !== expectedActive) {
    throw new Error("Room-context consent crossed its microphone boundary.");
  }
  return statusFromWire(receipt.active, receipt.expires_at_ms);
}

export async function readAmbientConsent(
  invoke: Invoke,
): Promise<AmbientConsentStatus> {
  const snapshot = await invoke<AmbientVoiceSnapshotWire>(
    "ambient_voice_snapshot",
  );
  return statusFromWire(
    snapshot.other_people_consent_active,
    snapshot.other_people_consent_until_ms,
  );
}

export async function beginAmbientConsent(
  invoke: Invoke,
  durationMs: number,
): Promise<AmbientConsentStatus> {
  if (
    !Number.isSafeInteger(durationMs)
    || durationMs < MIN_DURATION_MS
    || durationMs > MAX_DURATION_MS
  ) {
    throw new Error("Room-context duration must be between 1 minute and 2 hours.");
  }
  const receipt = await invoke<AmbientConsentReceiptWire>(
    "begin_ambient_other_people_consent",
    {
      durationMs,
      ownerConfirmed: true,
      otherPeopleConfirmed: true,
    },
  );
  return statusFromReceipt(receipt, true);
}

export async function withdrawAmbientConsent(
  invoke: Invoke,
): Promise<AmbientConsentStatus> {
  const receipt = await invoke<AmbientConsentReceiptWire>(
    "withdraw_ambient_other_people_consent",
  );
  return statusFromReceipt(receipt, false);
}
