import { describe, expect, it, vi } from "vitest";
import { establishMicrophoneGrant } from "./microphoneGrant";

/** A stream whose tracks record whether anyone let go of them. */
function streamOf(count: number): {
  stream: MediaStream;
  stopped: () => number;
} {
  let stopped = 0;
  const tracks = Array.from({ length: count }, () => ({
    stop: () => {
      stopped += 1;
    },
  }));
  return {
    stream: { getTracks: () => tracks } as unknown as MediaStream,
    stopped: () => stopped,
  };
}

function failWith(name: string, message = ""): Error {
  const error = new Error(message);
  error.name = name;
  return error;
}

describe("establishMicrophoneGrant", () => {
  it("reports the grant and releases the microphone again", async () => {
    const { stream, stopped } = streamOf(2);
    const getUserMedia = vi.fn(async () => stream);

    const grant = await establishMicrophoneGrant({ getUserMedia });

    expect(grant).toEqual({ granted: true });
    // The point of the call is the decision, not the audio. Leaving the input
    // open would light the recording indicator for a stream nobody reads.
    expect(stopped()).toBe(2);
  });

  it("asks with bare audio, not the voice path's constraints", async () => {
    // A `sampleRate` macOS cannot satisfy comes back as OverconstrainedError,
    // which would be read as a refusal by a user who granted it.
    const { stream } = streamOf(1);
    const getUserMedia = vi.fn(async () => stream);

    await establishMicrophoneGrant({ getUserMedia });

    expect(getUserMedia).toHaveBeenCalledWith({ audio: true, video: false });
  });

  it("turns a declined prompt into somewhere to go", async () => {
    const getUserMedia = vi.fn(async () => {
      throw failWith("NotAllowedError", "Permission denied");
    });

    const grant = await establishMicrophoneGrant({ getUserMedia });

    expect(grant.granted).toBe(false);
    expect(grant.granted === false && grant.reason).toContain("System Settings");
  });

  it("distinguishes no microphone from a refused one", async () => {
    const grant = await establishMicrophoneGrant({
      getUserMedia: async () => {
        throw failWith("NotFoundError");
      },
    });

    expect(grant).toEqual({
      granted: false,
      reason: "no microphone input device is available",
    });
  });

  it("distinguishes a microphone another app is holding", async () => {
    const grant = await establishMicrophoneGrant({
      getUserMedia: async () => {
        throw failWith("NotReadableError");
      },
    });

    expect(grant.granted === false && grant.reason).toContain("in use by something else");
  });

  it("keeps the detail of a failure it has no name for", async () => {
    const grant = await establishMicrophoneGrant({
      getUserMedia: async () => {
        throw failWith("SomethingNew", "the audio unit went away");
      },
    });

    expect(grant.granted === false && grant.reason).toContain(
      "the audio unit went away",
    );
  });

  it("says so when the build cannot ask at all", async () => {
    // `navigator.mediaDevices` is undefined on an insecure origin. Reporting
    // that as "refused" would send him to System Settings to fix something
    // that is not there.
    const grant = await establishMicrophoneGrant(undefined);

    expect(grant.granted).toBe(false);
    expect(grant.granted === false && grant.reason).toContain(
      "no microphone access at all",
    );
  });

  it("does not report a grant that never resolved", async () => {
    const grant = await establishMicrophoneGrant({
      getUserMedia: async () => {
        throw failWith("AbortError");
      },
    });

    expect(grant.granted).toBe(false);
  });
});
