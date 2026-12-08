/**
 * Ask macOS for the microphone from the one process that can show the prompt.
 *
 * # Why this file exists
 *
 * The wake word runs in `eevee-wake`, a helper the app spawns in the
 * background. It has no window. When its microphone authorization is
 * `.notDetermined` — which, for an ad-hoc signed bundle, is the state after
 * *every* reinstall, because the code identity TCC recorded no longer matches —
 * `AVCaptureDevice.requestAccess` needs to display a dialog, and a headless
 * child never gets one. So it sat in its run loop, alive, holding no
 * microphone, forever. The wake word had never armed once in the installed app.
 *
 * The app can prompt: it has a window and it declares
 * `NSMicrophoneUsageDescription`. And macOS attributes a spawned child to its
 * responsible process, so a grant held by the app is a grant the helper reads
 * as `.authorized`. That was observed the other way round first — the same
 * helper binary, run from a terminal, arms instantly under the terminal's
 * grant.
 *
 * Hence: ask here, through the same `getUserMedia` the voice path already uses,
 * and only arm the helper afterwards.
 *
 * The stream is released immediately. This function wants the *decision*, not
 * the audio; holding an open input device the rest of the app is about to open
 * for itself would light the recording indicator for no reason.
 */

/** The decision, and — when it went against us — something he can act on. */
export type MicrophoneGrant =
  | { granted: true }
  | { granted: false; reason: string };

/** Just enough of `navigator.mediaDevices` to ask, so tests need no DOM. */
export interface MicrophoneSource {
  getUserMedia(constraints: MediaStreamConstraints): Promise<MediaStream>;
}

/**
 * Turn a `getUserMedia` rejection into a sentence about his machine.
 *
 * The DOM names are precise and useless to read: `NotAllowedError` is "you
 * clicked Don't Allow, or something above this app already said no",
 * `NotFoundError` is "there is no microphone". Both are things he can fix, and
 * neither is fixed by being told its class name.
 */
function describe(error: unknown): string {
  const name = error instanceof Error ? error.name : "";
  switch (name) {
    case "NotAllowedError":
    case "SecurityError":
      return (
        "microphone access was refused — allow Eevee in System Settings " +
        "> Privacy & Security > Microphone"
      );
    case "NotFoundError":
    case "OverconstrainedError":
      return "no microphone input device is available";
    case "NotReadableError":
      return "the microphone is in use by something else and could not be opened";
    default: {
      const detail = error instanceof Error ? error.message : String(error);
      return detail.trim().length > 0
        ? `the microphone could not be opened: ${detail}`
        : "the microphone could not be opened";
    }
  }
}

/**
 * Ask for the microphone and let it go again.
 *
 * Resolves with the decision rather than throwing, because every caller wants
 * to carry on either way: granted means arm the wake word, refused means say
 * why and don't.
 */
export async function establishMicrophoneGrant(
  source: MicrophoneSource | undefined,
): Promise<MicrophoneGrant> {
  if (!source || typeof source.getUserMedia !== "function") {
    return {
      granted: false,
      reason: "this build has no microphone access at all",
    };
  }
  let stream: MediaStream | undefined;
  try {
    // Bare `audio: true`. The voice path asks for 16 kHz mono with echo
    // cancellation because it is going to *use* the samples; this call only
    // needs the permission, and a constraint macOS cannot satisfy would come
    // back as `OverconstrainedError` — a refusal that isn't one.
    stream = await source.getUserMedia({ audio: true, video: false });
  } catch (error) {
    return { granted: false, reason: describe(error) };
  } finally {
    // In `finally` so an exception thrown after the stream was handed over —
    // a disposal check in the caller, anything — cannot leak an open
    // microphone with the recording indicator lit.
    for (const track of stream?.getTracks() ?? []) {
      try {
        track.stop();
      } catch {
        // A track that refuses to stop is not a reason to report the grant as
        // refused. It was granted; that is what the caller asked.
      }
    }
  }
  return { granted: true };
}
