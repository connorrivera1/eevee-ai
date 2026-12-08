export const UNSOLICITED_VOICE_STORAGE_KEY = "eevee.unsolicitedVoice";
export const UNSOLICITED_VOICE_LAST_AT_KEY = "eevee.unsolicitedVoice.lastAtMs";
export const UNSOLICITED_VOICE_GAP_MS = 10 * 60_000;

type StorageLike = Pick<Storage, "getItem" | "setItem">;

export interface UnsolicitedVoiceClaim {
  nowMs?: number;
  urgent?: boolean;
  ownerPlannedSequence?: boolean;
  storage?: StorageLike | null;
}

function browserStorage(): StorageLike | null {
  if (typeof window === "undefined") return null;
  try {
    return window.localStorage;
  } catch {
    return null;
  }
}

/**
 * Atomically reserves one unsolicited voice turn across webview reloads.
 * Direct replies never call this function and remain audible.
 */
export function claimUnsolicitedVoice({
  nowMs = Date.now(),
  urgent = false,
  ownerPlannedSequence = false,
  storage = browserStorage(),
}: UnsolicitedVoiceClaim = {}): boolean {
  if (!storage) return true;

  try {
    if (storage.getItem(UNSOLICITED_VOICE_STORAGE_KEY) === "off") return false;

    const previous = Number(storage.getItem(UNSOLICITED_VOICE_LAST_AT_KEY));
    if (
      !urgent &&
      !ownerPlannedSequence &&
      Number.isFinite(previous) &&
      previous > 0 &&
      nowMs - previous < UNSOLICITED_VOICE_GAP_MS
    ) {
      return false;
    }

    storage.setItem(UNSOLICITED_VOICE_LAST_AT_KEY, String(nowMs));
    return true;
  } catch {
    // A disabled or unavailable WebKit storage database must not break speech.
    return true;
  }
}
