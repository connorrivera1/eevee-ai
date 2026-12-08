import { describe, expect, it, vi } from "vitest";
import {
  CAPTURE_SAMPLE_RATE,
  LocalTranscription,
  decodeAndResamplePcm,
  explicitlyInvokesEevee,
  hasStrongSelfDirectedMarkers,
  type TranscriptSource,
} from "./localTranscription";
import {
  type AmbientStreamingInterruptionReceipt,
  observeAmbientAudioTurn,
  type AmbientAudioTurnReceipt,
} from "./ambientAudioTurn";
import { encodePcm } from "./turnAudio";

/**
 * A scripted room and clock, so a six-hundred-millisecond silence costs a test
 * nothing and the arbitration can be driven deterministically.
 */
function harness(
  transcribe: (pcm: string) => Promise<string>,
  options: {
    chunkMs?: number;
    judge?: () => {
      answer: boolean;
      reason: string;
      status: string;
      source?: "live_room" | "television" | "video_playback" | "music" | "unknown";
    };
    emergency?: (args?: Record<string, unknown>) => {
      state: string;
      confirmation_request?: {
        challenge_id: string;
        prompt: string;
        channel: string;
        issued_at_ms: number;
        expires_at_ms: number;
      } | null;
      confirmation_result?: string | null;
      action_ready: boolean;
      external_action_performed: boolean;
      calibration_loaded: boolean;
      observed_signal_count: number;
    };
    ambient?: (args?: Record<string, unknown>) => AmbientAudioTurnReceipt;
    streaming?: boolean;
    streamingReceipt?: (
      args?: Record<string, unknown>,
    ) => AmbientStreamingInterruptionReceipt;
    interruptionPromptAccepted?: boolean;
  } = {},
) {
  const chunkMs = options.chunkMs ?? 50;
  let clock = 0;
  const committed: Array<{ text: string; source: TranscriptSource }> = [];
  const logs: string[] = [];
  const emergencyPrompts: string[] = [];
  const interruptionPrompts: string[] = [];
  const emergencyStates: string[] = [];
  const invoke = vi.fn(async (command: string, args?: Record<string, unknown>) => {
    if (command === "judge_turn") {
      const judgement = options.judge?.() ?? {
        answer: true,
        reason: "owner",
        status: "verified",
        source: "live_room" as const,
      };
      return {
        source_confidence: judgement.reason === "playback-source" ? 100 : 90,
        ...judgement,
      } as never;
    }
    if (command === "observe_ambient_audio_turn") {
      if (options.ambient) return options.ambient(args) as never;
      const judgement = options.judge?.() ?? {
        answer: true,
        reason: "owner",
        status: "verified",
      };
      return {
        judgement,
        ambient: {
          decision: {
            should_respond: judgement.answer,
            state: judgement.answer ? "ADDRESSED" : "OBSERVE_ONLY",
            addressee: judgement.answer ? "CONNOR_TO_EEVEE" : "UNCERTAIN",
            reason: judgement.answer ? "verified invitation" : "silence wins",
          },
          recorded_locally: true,
          rolling_records: 1,
        },
      } as never;
    }
    if (command === "evaluate_streaming_ambient_interruption") {
      return (options.streamingReceipt?.(args) ?? {
        stable_cue: null,
      }) as never;
    }
    if (command === "emergency_process_voice_turn") {
      return (options.emergency?.(args) ?? {
        state: "NORMAL",
        confirmation_request: null,
        confirmation_result: null,
        action_ready: false,
        external_action_performed: false,
        calibration_loaded: false,
        observed_signal_count: 0,
      }) as never;
    }
    if (command !== "transcribe_locally") throw new Error(`unexpected ${command}`);
    return transcribe(String(args?.pcmBase64 ?? ""));
  });
  const transcribeCalls = () =>
    invoke.mock.calls.filter(([command]) => command === "transcribe_locally");

  const unit = new LocalTranscription({
    invoke: invoke as never,
    onCommitted: (text, source) => committed.push({ text, source }),
    log: (message) => logs.push(message),
    isExplicitlyInvited: () => true,
    onEmergencyPrompt: (prompt) => emergencyPrompts.push(prompt),
    onInterruptionPrompt: (prompt) => {
      interruptionPrompts.push(prompt);
      return options.interruptionPromptAccepted ?? true;
    },
    streamingInterruptionEnabled: options.streaming ?? false,
    onEmergencyState: (receipt) => emergencyStates.push(receipt.state),
    now: () => clock,
  });

  /** One chunk of audio at a given loudness, advancing the clock. */
  const feed = (rms: number, count: number) => {
    for (let index = 0; index < count; index += 1) {
      const samples = new Int16Array(Math.round((CAPTURE_SAMPLE_RATE * chunkMs) / 1000));
      samples.fill(Math.round(rms * 32_000));
      unit.observe(samples.buffer, rms);
      clock += chunkMs;
    }
  };

  /** A complete utterance: room, speech, then enough silence to end it. */
  const speak = (rms = 0.08) => {
    feed(0.001, 12); // calibration plus a little room
    feed(rms, 20); // a second of him
    feed(0.001, 20); // a second of silence
  };

  return {
    unit,
    committed,
    logs,
    invoke,
    transcribeCalls,
    emergencyPrompts,
    interruptionPrompts,
    emergencyStates,
    feed,
    speak,
    tick: () => clock,
  };
}

function authorizedAmbientInterruption(): AmbientAudioTurnReceipt {
  return {
    judgement: {
      answer: true,
      reason: "owner",
      status: "verified",
      source: "live_room",
      source_confidence: 100,
    },
    ambient: {
      decision: {
        should_respond: true,
        state: "INTERRUPTION_JUSTIFIED",
        addressee: "UNCERTAIN",
        reason: "the calibrated reflex layer justified one interruption",
      },
      recorded_locally: true,
      rolling_records: 1,
    },
    interruption: {
      cue: "protected_branch_rewrite",
      allowed: true,
      prompt: "Connor—hold up.",
      should_inspect_with_primary_brain: true,
      reflex: {
        decision: {
          action: "IMMEDIATE_INTERRUPT",
          score: 300,
          recent_interruption_penalty: 0,
          reason: "reviewed fixture cleared the immediate threshold",
        },
        calibration_loaded: true,
        calibration_receipt_sha256: "a".repeat(64),
        calibration_issue: null,
      },
    },
  };
}

function authorizedStreamingInterruption(): AmbientStreamingInterruptionReceipt {
  const committed = authorizedAmbientInterruption();
  return {
    stable_cue: "protected_branch_rewrite",
    judgement: committed.judgement,
    participation: committed.ambient.decision,
    interruption: committed.interruption,
    grant_token: "b".repeat(32),
  };
}

describe("LocalTranscription", () => {
  it("makes an unfinished turn inert when capture stops", async () => {
    let releaseTranscript: ((text: string) => void) | undefined;
    const pendingTranscript = new Promise<string>((resolve) => {
      releaseTranscript = resolve;
    });
    const test = harness(() => pendingTranscript);
    test.unit.start();
    test.speak();
    await vi.waitFor(() => expect(test.transcribeCalls()).toHaveLength(1));

    test.unit.stop();
    releaseTranscript?.("Eevee, answer this stale turn");
    await Promise.resolve();
    await Promise.resolve();

    expect(test.committed).toHaveLength(0);
    expect(test.emergencyPrompts).toHaveLength(0);
    expect(test.invoke.mock.calls.map(([command]) => command))
      .not.toContain("emergency_process_voice_turn");
    expect(test.invoke.mock.calls.map(([command]) => command))
      .not.toContain("observe_ambient_audio_turn");
  });

  it("decodes little-endian wake audio and resamples it to the local capture rate", () => {
    const source = Int16Array.from([0, 8_000, 16_000, -8_000, -16_000, 0]);
    const decoded = decodeAndResamplePcm(encodePcm(source), 24_000);
    expect(decoded).not.toBeNull();
    expect(decoded).toHaveLength(4);
    expect(decoded?.[0]).toBe(0);
    expect(decoded?.some((sample) => sample < 0)).toBe(true);
    expect(decodeAndResamplePcm("not base64!", 24_000)).toBeNull();
    expect(decodeAndResamplePcm(encodePcm(source), 0)).toBeNull();
  });

  it("prepends wake pre-roll so the invocation and first words are transcribed", async () => {
    const { unit, committed, feed, transcribeCalls } = harness(async () => "Eevee, check it");
    unit.start();

    // The helper hands over 24kHz PCM: quiet lead-in, then the wake and the
    // run-on beginning of the request. Live microphone silence closes it.
    const preroll = new Int16Array(24_000 * 3 / 2);
    preroll.fill(32, 0, 12_000);
    preroll.fill(2_600, 12_000);
    expect(unit.seedPreroll(encodePcm(preroll), 24_000)).toBe(true);
    feed(0.001, 20);

    await vi.waitFor(() => expect(committed).toHaveLength(1));
    expect(transcribeCalls()).toHaveLength(1);
    expect(transcribeCalls()[0][1]).toMatchObject({ rate: CAPTURE_SAMPLE_RATE });
    expect(String(transcribeCalls()[0][1]?.pcmBase64).length).toBeGreaterThan(20_000);
  });

  it("treats direct vocatives as invitations without treating every name mention as one", () => {
    for (const direct of [
      "Eevee?",
      "Hey Eevee",
      "Eevee, check the migration",
      "What do you think, Eevee?",
      "So, Eevee, what do you think?",
      "Thanks Eevee",
    ]) {
      expect(explicitlyInvokesEevee(direct), direct).toBe(true);
    }
    for (const mention of [
      "I told Eevee yesterday",
      "The Eevee service restarted",
      "Does Connor use Eevee?",
      "Eevee is my assistant",
      "We were discussing Eevee and Meridian",
    ]) {
      expect(explicitlyInvokesEevee(mention), mention).toBe(false);
    }
  });

  it("marks only strong transcript evidence as thinking aloud", () => {
    for (const thought of [
      "Why the hell is this returning null?",
      "Okay, so let me trace this again",
      "I can't figure out why the migration is stuck",
    ]) {
      expect(hasStrongSelfDirectedMarkers(thought), thought).toBe(true);
    }
    for (const addressed of [
      "Why is Meridian returning null?",
      "Can you trace this again?",
      "Eevee, why is this returning null?",
    ]) {
      expect(hasStrongSelfDirectedMarkers(addressed), addressed).toBe(false);
    }
  });

  it("does not let the renderer assert speaker identity or audio source", async () => {
    const invoke = vi.fn(async () => ({
      judgement: {
        answer: false,
        reason: "verification-unavailable",
        status: "unavailable",
        source: "unknown",
      },
      ambient: {
        decision: {
          should_respond: false,
          state: "OBSERVE_ONLY",
          addressee: "UNCERTAIN",
          reason: "source unknown",
        },
        recorded_locally: true,
        rolling_records: 1,
      },
    }));
    await observeAmbientAudioTurn(invoke as never, {
      pcmBase64: "AA==",
      rate: CAPTURE_SAMPLE_RATE,
      transcript: "Eevee?",
      observedAtMs: 1,
      explicitlyInvited: true,
      explicitEeveeInvocation: true,
    });
    expect(invoke).toHaveBeenCalledWith(
      "observe_ambient_audio_turn",
      expect.not.objectContaining({ source: expect.anything(), speakerStatus: expect.anything() }),
    );
  });

  it("rejects calibrated playback before local transcription", async () => {
    const { unit, committed, logs, invoke, transcribeCalls, speak } = harness(
      async () => "Eevee, look at this",
      {
        judge: () => ({
          answer: false,
          reason: "playback-source",
          status: "verified",
          source: "television",
        }),
      },
    );
    unit.start();
    speak();
    await vi.waitFor(() =>
      expect(logs.some((message) => message.includes("rejected before transcription"))).toBe(true));

    expect(committed).toHaveLength(0);
    expect(transcribeCalls()).toHaveLength(0);
    expect(invoke).not.toHaveBeenCalledWith("emergency_process_voice_turn", expect.anything());
    expect(invoke).not.toHaveBeenCalledWith("observe_ambient_audio_turn", expect.anything());
  });

  it("exposes only the requested tail without consuming buffered audio", () => {
    const { unit } = harness(async () => "unused");
    unit.start();
    unit.observe(Int16Array.from([1, 2]).buffer, 0.001);
    unit.observe(Int16Array.from([3, 4]).buffer, 0.001);
    expect(Array.from(unit.recentAudio(3))).toEqual([2, 3, 4]);
    expect(Array.from(unit.recentAudio(4))).toEqual([1, 2, 3, 4]);
  });

  it("transcribes an utterance locally and commits it", async () => {
    const { unit, committed, invoke, transcribeCalls, speak } = harness(async () => "check the build");
    unit.start();
    speak();
    await vi.waitFor(() => expect(committed).toHaveLength(1));

    expect(committed[0]).toEqual({ text: "check the build", source: "local" });
    const calls = transcribeCalls();
    expect(calls).toHaveLength(1);
    const commands = invoke.mock.calls.map(([command]) => command);
    expect(commands.indexOf("judge_turn")).toBeLessThan(commands.indexOf("transcribe_locally"));
    // The audio actually reached Rust, at the rate the capture path produces.
    expect(calls[0][1]).toMatchObject({ rate: CAPTURE_SAMPLE_RATE });
    expect(String(calls[0][1]?.pcmBase64).length).toBeGreaterThan(100);
  });

  it("starts the exact calibrated reflex cue then routes the full turn to cognition", async () => {
    const { unit, committed, interruptionPrompts, speak } = harness(
      async () => "I'm just going to force-push main",
      { ambient: authorizedAmbientInterruption },
    );
    unit.start();
    speak();
    await vi.waitFor(() => expect(committed).toHaveLength(1));

    expect(interruptionPrompts).toEqual(["Connor—hold up."]);
    expect(committed[0]).toEqual({
      text: "I'm just going to force-push main",
      source: "local",
    });
  });

  it("starts a stable local streaming interruption before endpointing and never duplicates it", async () => {
    let finalArgs: Record<string, unknown> | undefined;
    const test = harness(
      async () => "I'm just going to force push main",
      {
        streaming: true,
        streamingReceipt: authorizedStreamingInterruption,
        ambient: (args) => {
          finalArgs = args;
          return authorizedAmbientInterruption();
        },
      },
    );
    test.unit.start();
    test.feed(0.001, 12);
    test.feed(0.08, 6);
    await vi.waitFor(() => expect(test.transcribeCalls()).toHaveLength(1));
    test.feed(0.08, 6);
    await vi.waitFor(() => expect(test.interruptionPrompts).toEqual(["Connor—hold up."]));

    expect(test.committed).toHaveLength(0);
    expect(test.invoke).toHaveBeenCalledWith(
      "evaluate_streaming_ambient_interruption",
      expect.objectContaining({
        previousTranscript: "I'm just going to force push main",
        currentTranscript: "I'm just going to force push main",
      }),
    );

    test.feed(0.001, 20);
    await vi.waitFor(() => expect(test.committed).toHaveLength(1));
    expect(test.interruptionPrompts).toEqual(["Connor—hold up."]);
    expect(finalArgs).toMatchObject({
      partialInterruptionGrantToken: "b".repeat(32),
    });
    expect(test.committed[0]).toEqual({
      text: "I'm just going to force push main",
      source: "local",
    });
  });

  it("keeps a transient or retracted streaming hypothesis silent", async () => {
    let preview = 0;
    const test = harness(
      async () => (++preview === 1
        ? "I'm going to force push main"
        : "I'm not going to force push main"),
      {
        streaming: true,
        streamingReceipt: () => ({ stable_cue: null }),
      },
    );
    test.unit.start();
    test.feed(0.001, 12);
    test.feed(0.08, 6);
    await vi.waitFor(() => expect(test.transcribeCalls()).toHaveLength(1));
    test.feed(0.08, 6);
    await vi.waitFor(() => expect(test.invoke).toHaveBeenCalledWith(
      "evaluate_streaming_ambient_interruption",
      expect.objectContaining({
        previousTranscript: "I'm going to force push main",
        currentTranscript: "I'm not going to force push main",
      }),
    ));
    expect(test.interruptionPrompts).toHaveLength(0);
    expect(test.committed).toHaveLength(0);
    test.unit.stop();
  });

  it("rejects a malformed streaming authorization and invalidates an in-flight preview on stop", async () => {
    const malformed = harness(
      async () => "I'm going to force push main",
      {
        streaming: true,
        streamingReceipt: () => {
          const receipt = authorizedStreamingInterruption();
          receipt.grant_token = "renderer-claimed";
          return receipt;
        },
      },
    );
    malformed.unit.start();
    malformed.feed(0.001, 12);
    malformed.feed(0.08, 6);
    await vi.waitFor(() => expect(malformed.transcribeCalls()).toHaveLength(1));
    malformed.feed(0.08, 6);
    await vi.waitFor(() => expect(
      malformed.logs.some((line) => line.includes("denied or deferred")),
    ).toBe(true));
    expect(malformed.interruptionPrompts).toHaveLength(0);

    let release: ((text: string) => void) | undefined;
    const pending = new Promise<string>((resolve) => {
      release = resolve;
    });
    const stale = harness(() => pending, { streaming: true });
    stale.unit.start();
    stale.feed(0.001, 12);
    stale.feed(0.08, 6);
    await vi.waitFor(() => expect(stale.transcribeCalls()).toHaveLength(1));
    stale.unit.stop();
    release?.("I'm going to force push main");
    await Promise.resolve();
    await Promise.resolve();
    expect(stale.interruptionPrompts).toHaveLength(0);
    expect(stale.invoke.mock.calls.map(([command]) => command))
      .not.toContain("evaluate_streaming_ambient_interruption");
  });

  it("keeps an interruption private when its mouth or calibration receipt is unavailable", async () => {
    const refusedMouth = harness(
      async () => "I'm going to force push main",
      {
        ambient: authorizedAmbientInterruption,
        interruptionPromptAccepted: false,
      },
    );
    refusedMouth.unit.start();
    refusedMouth.speak();
    await vi.waitFor(() => expect(
      refusedMouth.logs.some((line) => line.includes("prompt was unavailable")),
    ).toBe(true));
    expect(refusedMouth.committed).toHaveLength(0);

    const missingCalibration = harness(
      async () => "I'm going to drop the production database",
      {
        ambient: () => {
          const receipt = authorizedAmbientInterruption();
          receipt.interruption!.reflex.calibration_loaded = false;
          return receipt;
        },
      },
    );
    missingCalibration.unit.start();
    missingCalibration.speak();
    await vi.waitFor(() => expect(
      missingCalibration.logs.some((line) => line.includes("receipt failed closed")),
    ).toBe(true));
    expect(missingCalibration.interruptionPrompts).toHaveLength(0);
    expect(missingCalibration.committed).toHaveLength(0);
  });

  it("routes an armed emergency invocation to the exact prompt without cognition", async () => {
    const { unit, committed, emergencyPrompts, invoke, speak } = harness(
      async () => "Eevee?",
      {
        emergency: () => ({
          state: "CONFIRMATION_PENDING",
          confirmation_request: {
            challenge_id: "emergency-confirmation-1",
            prompt: "Are you sure?",
            channel: "spoken",
            issued_at_ms: 1_000,
            expires_at_ms: 6_000,
          },
          confirmation_result: null,
          action_ready: false,
          external_action_performed: false,
          calibration_loaded: true,
          observed_signal_count: 0,
        }),
      },
    );
    unit.start();
    speak();
    await vi.waitFor(() => expect(emergencyPrompts).toEqual(["Are you sure?"]));

    expect(committed).toHaveLength(0);
    expect(invoke).not.toHaveBeenCalledWith("observe_ambient_audio_turn", expect.anything());
  });

  it("binds emergency confirmation to the backend challenge and never submits it normally", async () => {
    let transcription = 0;
    let emergencyTurn = 0;
    const { unit, committed, emergencyPrompts, invoke, speak } = harness(
      async () => (++transcription === 1 ? "Eevee" : "yes"),
      {
        emergency: (args) => {
          emergencyTurn += 1;
          if (emergencyTurn === 1) {
            return {
              state: "CONFIRMATION_PENDING",
              confirmation_request: {
                challenge_id: "emergency-confirmation-7",
                prompt: "Are you sure?",
                channel: "spoken",
                issued_at_ms: 1_000,
                expires_at_ms: 6_000,
              },
              confirmation_result: null,
              action_ready: false,
              external_action_performed: false,
              calibration_loaded: true,
              observed_signal_count: 0,
            };
          }
          expect(args?.challengeId).toBe("emergency-confirmation-7");
          return {
            state: "CONFIRMED",
            confirmation_request: null,
            confirmation_result: "confirmed",
            action_ready: true,
            external_action_performed: false,
            calibration_loaded: true,
            observed_signal_count: 0,
          };
        },
      },
    );
    unit.start();
    speak();
    await vi.waitFor(() => expect(emergencyPrompts).toEqual(["Are you sure?"]));
    speak();
    await vi.waitFor(() => expect(emergencyTurn).toBe(2));

    expect(committed).toHaveLength(0);
    expect(invoke).not.toHaveBeenCalledWith("observe_ambient_audio_turn", expect.anything());
  });

  it("keeps pending emergency confirmation private when the backend gate fails", async () => {
    let transcriptTurn = 0;
    let emergencyTurn = 0;
    const { unit, committed, emergencyPrompts, invoke, logs, speak } = harness(
      async () => (++transcriptTurn === 1 ? "Eevee?" : "yes"),
      {
        emergency: () => {
          emergencyTurn += 1;
          if (emergencyTurn === 1) {
            return {
              state: "CONFIRMATION_PENDING",
              confirmation_request: {
                challenge_id: "emergency-confirmation-private",
                prompt: "Are you sure?",
                channel: "spoken",
                issued_at_ms: 1_000,
                expires_at_ms: 6_000,
              },
              confirmation_result: null,
              action_ready: false,
              external_action_performed: false,
              calibration_loaded: true,
              observed_signal_count: 3,
            };
          }
          throw new Error("emergency verifier unavailable");
        },
      },
    );
    unit.start();
    speak();
    await vi.waitFor(() => expect(emergencyPrompts).toEqual(["Are you sure?"]));
    speak();
    await vi.waitFor(() =>
      expect(logs.some((line) => line.includes("emergency verifier unavailable"))).toBe(true));

    expect(committed).toHaveLength(0);
    expect(invoke).not.toHaveBeenCalledWith("observe_ambient_audio_turn", expect.anything());
  });

  /**
   * The property the whole design rests on: a local path that fails must be
   * invisible, not fatal. Silence is this project's worst outcome and it has
   * already shipped more than once.
   */
  it("leaves the turn to Scribe when local transcription throws", async () => {
    const { unit, committed, logs, speak } = harness(async () => {
      throw new Error("whisper-server is not installed");
    });
    unit.start();
    speak();
    await vi.waitFor(() => expect(logs.some((l) => l.includes("whisper-server"))).toBe(true));

    expect(committed).toHaveLength(0);
    // And Scribe is still allowed to answer, which is the half that matters.
    expect(unit.scribeCommitted()).toBe(true);
  });

  it("leaves the turn to Scribe when local transcription hears nothing", async () => {
    const { unit, committed, logs, speak } = harness(async () => "   ");
    unit.start();
    speak();
    await vi.waitFor(() => expect(logs.some((l) => l.includes("heard nothing"))).toBe(true));

    expect(committed).toHaveLength(0);
    expect(unit.scribeCommitted()).toBe(true);
  });

  it("drops Scribe's transcript when the local one answered first", async () => {
    const { unit, committed, logs, speak } = harness(async () => "open the map");
    unit.start();
    speak();
    await vi.waitFor(() => expect(committed).toHaveLength(1));

    // Scribe's commit arrives a beat later, as it will whenever local wins.
    expect(unit.scribeCommitted()).toBe(false);
    expect(logs.some((l) => l.includes("scribe transcript dropped"))).toBe(true);
    // One request, answered once.
    expect(committed).toHaveLength(1);
  });

  it("drops the local transcript when Scribe answered first", async () => {
    let release: (value: string) => void = () => undefined;
    const { unit, committed, logs, speak, transcribeCalls, invoke } = harness(
      () => new Promise<string>((resolve) => { release = resolve; }),
    );
    unit.start();
    speak();
    // Wait for the local STT call before using the hook, or this resolves a
    // promise nobody holds.
    await vi.waitFor(() => expect(transcribeCalls()).toHaveLength(1));

    // Scribe wins the race while whisper is still working.
    expect(unit.scribeCommitted()).toBe(true);
    release("open the map");
    await vi.waitFor(() => expect(logs.some((l) => l.includes("Scribe answered first"))).toBe(true));
    expect(committed).toHaveLength(0);
    expect(invoke).not.toHaveBeenCalledWith("emergency_process_voice_turn", expect.anything());
  });

  /**
   * The bug that made her deaf, pinned.
   *
   * The first version held the local claim until new speech arrived. That reads
   * as careful and is the opposite: a session where audio chunks stop flowing —
   * a muted microphone, a torn-down worklet, a test that drives commits
   * directly — never releases the claim, so every later Scribe commit is
   * dropped and she stops answering entirely. Four existing tests in
   * hermesVoice.test.ts caught it, which is the only reason it is not in the
   * installed app right now.
   */
  it("never suppresses more than one Scribe commit, whatever happens to the audio", async () => {
    const { unit, speak, committed } = harness(async () => "first thing");
    unit.start();
    speak();
    await vi.waitFor(() => expect(committed).toHaveLength(1));

    // Scribe's late transcript for the utterance already answered: dropped.
    expect(unit.scribeCommitted()).toBe(false);
    // Every subsequent commit gets through, with no audio observed in between.
    // This is the case that silenced her.
    expect(unit.scribeCommitted()).toBe(true);
    expect(unit.scribeCommitted()).toBe(true);
  });

  it("stops suppressing once the window has passed, even with no Scribe commit at all", async () => {
    let clock = 0;
    const committed: Array<{ text: string; source: TranscriptSource }> = [];
    const unit = new LocalTranscription({
      invoke: (async (command: string) =>
        command === "observe_ambient_audio_turn"
          ? {
                judgement: { answer: true, reason: "owner", status: "verified" },
                ambient: {
                  decision: { should_respond: true, state: "ADDRESSED" },
                  recorded_locally: true,
                  rolling_records: 1,
                },
              }
          : command === "emergency_process_voice_turn"
            ? {
                state: "NORMAL",
                action_ready: false,
                external_action_performed: false,
                calibration_loaded: false,
                observed_signal_count: 0,
              }
            : "answered") as never,
      onCommitted: (text, source) => committed.push({ text, source }),
      log: () => undefined,
      isExplicitlyInvited: () => true,
      now: () => clock,
    });
    unit.start();
    for (const [rms, count] of [[0.001, 12], [0.08, 20], [0.001, 20]] as const) {
      for (let index = 0; index < count; index += 1) {
        const samples = new Int16Array(800);
        samples.fill(Math.round(rms * 32_000));
        unit.observe(samples.buffer, rms);
        clock += 50;
      }
    }
    await vi.waitFor(() => expect(committed).toHaveLength(1));

    // A long time later — he has walked away and come back — a Scribe commit
    // must not still be suppressed by a win from before lunch.
    clock += 60_000;
    expect(unit.scribeCommitted()).toBe(true);
  });

  /**
   * The television incident, pinned.
   *
   * First live night of these ears: the room's TV committed four turns in a
   * minute — "I'm going to talk to you about some slaves. You drink?" — and
   * she answered every one, over his evening. The transcript was fluent,
   * grammatical English; no wording test can catch it. The only property that
   * separates the TV from him is whose voice it is, and that gate now sits in
   * front of transcription on this ear exactly as it has on the socket path
   * since the TikTok-audio incident.
   */
  it("keeps a non-owner voice as local context without committing it", async () => {
    const { unit, committed, logs, transcribeCalls, speak } = harness(
      async () => "I'm going to talk to you about some slaves",
      { judge: () => ({ answer: false, reason: "not-his-voice", status: "refused" }) },
    );
    unit.start();
    speak();
    await vi.waitFor(() => expect(logs.some((l) => l.includes("kept as context"))).toBe(true));

    expect(committed).toHaveLength(0);
    // Represented locally for short-term continuity, never submitted as an
    // addressed cognition turn.
    expect(transcribeCalls()).toHaveLength(1);
    // And the refusal is not a claim — Scribe's own commit is still judged by
    // the session, not silenced by this one.
    expect(unit.scribeCommitted()).toBe(true);
  });

  it("drops whisper's stage directions instead of committing them", async () => {
    // "[BLANK_AUDIO]" committed as a turn on this path's first night. A
    // decoder describing the audio is not the owner saying something.
    for (const artifact of ["[BLANK_AUDIO]", "(music)", "[inaudible].", "(door closes)"]) {
      const { unit, committed, logs, speak } = harness(async () => artifact);
      unit.start();
      speak();
      await vi.waitFor(() => expect(logs.some((l) => l.includes("artifact"))).toBe(true));
      expect(committed).toHaveLength(0);
    }
  });

  it("surrenders banked audio at most once, and honestly", async () => {
    // What the bank holds depends on when Scribe commits. Before the local
    // endpointer fires, it is the utterance; after, `finish` has taken it and
    // only the room's tail remains — which is why the session's judge records
    // uncertainty and fails silent rather than pretending this is always the
    // sentence. What must hold either way is single-use: one utterance can
    // never vouch for two commits.
    const { unit, speak, transcribeCalls } = harness(
      () => new Promise<string>(() => undefined),
    );
    unit.start();
    speak();
    await vi.waitFor(() => expect(transcribeCalls()).toHaveLength(1));

    const banked = unit.takeScribeAudio();
    expect(banked).not.toBeNull();
    expect(unit.takeScribeAudio()).toBeNull();
  });

  it("answers two utterances in a row rather than claiming forever", async () => {
    const { unit, committed, speak } = harness(async () => "again");
    unit.start();
    speak();
    await vi.waitFor(() => expect(committed).toHaveLength(1));
    speak();
    await vi.waitFor(() => expect(committed).toHaveLength(2));
    expect(committed.every((entry) => entry.source === "local")).toBe(true);
  });

  it("never transcribes the same audio twice", async () => {
    const seen: string[] = [];
    const { unit, transcribeCalls, speak } = harness(async (pcm) => {
      seen.push(pcm);
      return "once";
    });
    unit.start();
    speak();
    await vi.waitFor(() => expect(transcribeCalls()).toHaveLength(1));
    speak();
    await vi.waitFor(() => expect(transcribeCalls()).toHaveLength(2));
    // Distinct audio each time: the buffer is taken, not copied and left.
    expect(seen[0]).not.toEqual(seen[1]);
  });

  it("does not call whisper for a room nobody spoke in", async () => {
    const { unit, invoke, feed } = harness(async () => "should not happen");
    unit.start();
    feed(0.001, 200); // ten seconds of an empty room
    expect(invoke).not.toHaveBeenCalled();
  });

  it("bounds what it buffers when an utterance never ends", async () => {
    // The endpointer's own ceiling normally cuts this; the memory bound exists
    // for the case it is mis-tuned and never fires at all.
    const { unit, invoke, feed } = harness(async () => "long", { chunkMs: 50 });
    unit.start();
    feed(0.001, 12);
    // Ninety seconds of unbroken speech — past the sixty-second buffer bound.
    feed(0.09, 1_800);
    await vi.waitFor(() => expect(invoke).toHaveBeenCalled());
    const encoded = String(invoke.mock.calls[0][1]?.pcmBase64);
    // 60s * 16000 samples * 2 bytes, base64 -> ~2.56MB. Comfortably bounded.
    expect(encoded.length).toBeLessThan(3_000_000);
  });
});

describe("the encoder the local path shares with the realtime one", () => {
  it("round-trips samples through base64", () => {
    const samples = Int16Array.from([0, 1, -1, 32_767, -32_768, 1234]);
    const decoded = Uint8Array.from(atob(encodePcm(samples)), (c) => c.charCodeAt(0));
    expect(new Int16Array(decoded.buffer)).toEqual(samples);
  });

  it("encodes an utterance too long for a spread argument list", () => {
    // `String.fromCharCode(...bytes)` throws somewhere past ~100k arguments,
    // which is about three seconds of speech — i.e. most real utterances. The
    // chunked loop is why this is a test rather than a comment.
    const samples = new Int16Array(CAPTURE_SAMPLE_RATE * 10);
    samples.fill(1_000);
    const encoded = encodePcm(samples);
    const decoded = Uint8Array.from(atob(encoded), (c) => c.charCodeAt(0));
    expect(decoded.byteLength).toBe(samples.byteLength);
    expect(new Int16Array(decoded.buffer)[0]).toBe(1_000);
  });
});
