import { describe, expect, it, vi } from "vitest";
import { buildRealtimeHandlers, type RealtimePhase } from "./useRealtimeVoice";
import { RealtimeSpeechQueue } from "./realtimeSpeech";
import { SPEECH_ABSOLUTE_MIN_RMS, SPEECH_CONFIDENT_RMS } from "./realtimeVoice";
import { FOLLOW_UP_WINDOW_MS, UNANSWERED_CEILING_MS } from "./useRealtimeVoice";

function wire(
  invokeImpl: (command: string, args?: Record<string, unknown>) => Promise<unknown> = async (
    command,
  ) => command === "observe_ambient_audio_turn"
    ? {
        judgement: { answer: true, reason: "owner", status: "verified", score: 0.91, note: null },
        ambient: {
          decision: { should_respond: true, state: "ADDRESSED", addressee: "CONNOR_TO_EEVEE" },
          recorded_locally: true,
          rolling_records: 1,
        },
      }
    : {},
  options: Record<string, unknown> = {},
  extra: Record<string, unknown> = {},
) {
  const phases: RealtimePhase[] = [];
  const errors: string[] = [];
  const ownerText = { current: "" };
  const invoke = vi.fn(invokeImpl);
  const onClosed = vi.fn();
  const spoken: string[] = [];
  const stopSpeaking = vi.fn();
  const speech = new RealtimeSpeechQueue({
    refine: async (phrase) => phrase,
    speak: (phrase) => {
      spoken.push(phrase);
    },
    stop: stopSpeaking,
  });
  const handlers = buildRealtimeHandlers({
    invoke: invoke as never,
    setPhase: (phase) => phases.push(phase),
    setError: (message) => errors.push(message),
    onClosed,
    ownerText,
    options: { invoke: invoke as never, ...options },
    speech,
    ...extra,
  });
  return { handlers, phases, errors, invoke, ownerText, onClosed, speech, spoken, stopSpeaking };
}

/** Let the speech chain and the promise that waits on it drain. */
async function settled() {
  for (let tick = 0; tick < 8; tick += 1) await Promise.resolve();
}

describe("realtime handlers", () => {
  it("stays silent when the audio held no words", async () => {
    // The owner's complaint, from his own log: "realtime heard:" — an empty
    // transcript, answered. A cough, a door, or a passing conversation commits
    // a turn; none of them is him talking to her.
    const { handlers } = wire();
    for (const wordless of ["", "   ", "[inaudible]", "background noise", "um", "hmm", "(music)"]) {
      expect(await handlers.shouldAnswer(wordless)).toBe(false);
    }
  });

  it("refuses a transcript whose microphone never rose above the room", async () => {
    // The failure he reported three times, and the one no wording test can
    // catch. These are verbatim from his own log while he was not speaking: a
    // Whisper-family decoder handed a quiet mic returns its most probable
    // sentence rather than nothing, and Eevee answered them.
    const room = { ambient: 0.0005 };
    const { handlers } = wire();
    expect(await handlers.shouldAnswer("我幫你。", { peak: 0.0002, ...room })).toBe(false);
    expect(await handlers.shouldAnswer("There you are.", { peak: 0.0020, ...room })).toBe(false);
    // This one is caught by the *other* layer, and that is the point of having
    // two: at 7.6x the room it clears the energy gate outright, and the script
    // check stops it because he does not speak Korean.
    expect(await handlers.shouldAnswer("원래보다는", { peak: 0.0038, ...room })).toBe(false);
    // The rule is about the audio, not the wording — an ordinary English
    // sentence is refused just the same when nobody made a sound.
    expect(await handlers.shouldAnswer("open the map", { peak: 0.0002, ...room })).toBe(false);
  });

  it("hears him at the level his microphone actually produces", async () => {
    // THE regression. The first gate was a hardcoded 0.01 floor, and his log
    // shows his loudest moment across an entire session was 0.0098 — so every
    // turn he ever spoke was thrown away and Eevee went completely deaf.
    // These are his real numbers; if this test fails she has stopped listening
    // to him again.
    const { handlers } = wire();
    for (const peak of [0.0098, 0.0090, 0.0084, 0.0082]) {
      expect(await handlers.shouldAnswer("open the map", {
        peak,
        ambient: 0.0005,
        pcm: "AAAA",
        rate: 24_000,
      })).toBe(true);
    }
  });

  it("does not lock him out of a room that is simply noisy", async () => {
    // A pure ratio test fails here: with the television on, ambient rises until
    // nothing he says is 3x above it. Loud-on-any-hardware skips the ratio.
    const { handlers } = wire();
    expect(await handlers.shouldAnswer("open the map", {
      peak: 0.05, ambient: 0.03, pcm: "AAAA", rate: 24_000,
    })).toBe(true);
    expect(await handlers.shouldAnswer("open the map", {
      peak: SPEECH_CONFIDENT_RMS, ambient: 0.9, pcm: "AAAA", rate: 24_000,
    })).toBe(true);
  });

  it("does not let a silent room certify its own noise floor", async () => {
    // The other direction: as ambient approaches zero, any faint tick clears a
    // ratio of 3. The absolute minimum is what stops that.
    const { handlers } = wire();
    expect(await handlers.shouldAnswer("Thank you.", { peak: 0.0009, ambient: 0.00001 })).toBe(false);
    expect(await handlers.shouldAnswer("Thank you.", {
      peak: SPEECH_ABSOLUTE_MIN_RMS,
      ambient: 0.00001,
      pcm: "AAAA",
      rate: 24_000,
    })).toBe(true);
  });

  it("says which of the two reasons it stayed quiet", async () => {
    // Silent-but-worded and loud-but-wordless are different bugs when this
    // misfires, and last night was lost to a log that could not tell them
    // apart.
    const { handlers, invoke } = wire();
    await handlers.shouldAnswer("我幫你。", { peak: 0.0002, ambient: 0.0005 });
    expect(invoke).toHaveBeenCalledWith("js_log", {
      message: expect.stringContaining("ignored a silent turn"),
    });
  });

  it("records the meter on an accepted turn too", async () => {
    // The only place his real speaking level is observable. Without it the last
    // round could see the gate was wrong but not what to set it to.
    const { handlers, invoke } = wire();
    await handlers.shouldAnswer("open the map", {
      peak: 0.0098, ambient: 0.0005, pcm: "AAAA", rate: 24_000,
    });
    expect(invoke).toHaveBeenCalledWith("js_log", {
      message: expect.stringMatching(/realtime answering.*peak 0\.0098 ambient 0\.0005 ratio 19\.6/u),
    });
  });

  it("stays silent when speaker audio is unavailable", async () => {
    const { handlers } = wire();
    expect(await handlers.shouldAnswer("open the map")).toBe(false);
    expect(await handlers.shouldAnswer("")).toBe(false);
  });

  it("answers when he actually said something", async () => {
    // The gate must not become a wall: the failure mode of over-tightening is
    // an Eevee who ignores him, which is worse than one who is occasionally
    // eager.
    const { handlers } = wire();
    for (const spoken of [
      "what is running",
      "hey",
      "no",
      "show me the map of London",
      "yes, open that",
    ]) {
      expect(await handlers.shouldAnswer(spoken, {
        peak: 0.05,
        ambient: 0.0005,
        pcm: "AAAA",
        rate: 24_000,
      })).toBe(true);
    }
  });

  it("says in the log why it stayed quiet", async () => {
    // An Eevee who correctly ignores a noise looks identical to a broken one
    // from outside. This is the line that tells them apart — and last night's
    // debugging round was lost to exactly that ambiguity.
    const { handlers, invoke } = wire();
    await handlers.shouldAnswer("");
    expect(invoke).toHaveBeenCalledWith("js_log", {
      message: expect.stringContaining("ignored a wordless turn"),
    });
  });

  it("stops speaking the instant he interrupts, not after a round trip", async () => {
    // The whole reason for moving to realtime, asserted end to end: the queue
    // is told to stop the moment the socket reports him speaking.
    const { handlers, stopSpeaking } = wire();
    handlers.onAssistantDelta?.("Six workers are live. ");
    handlers.onOwnerStartedSpeaking();
    expect(stopSpeaking).toHaveBeenCalled();
  });

  it("speaks streamed text through the synthesiser, phrase by phrase", async () => {
    const { handlers, speech, spoken } = wire();
    handlers.onAssistantDelta?.("Six workers are live. ");
    await speech.idle();
    expect(spoken).toEqual(["Six workers are live."]);
  });

  it("yields the moment he starts talking, mid-reply", () => {
    // The property this whole change exists for. A cascade can only stop after
    // it has finished; this reports "listening" while she is still speaking.
    const { handlers, phases } = wire();
    handlers.onAssistantText("Six processes");
    expect(phases.at(-1)).toBe("speaking");
    handlers.onOwnerStartedSpeaking();
    expect(phases.at(-1)).toBe("listening");
  });

  it("records a finished exchange so the log has no realtime-shaped hole", async () => {
    const onExchange = vi.fn();
    const { handlers, invoke } = wire(undefined, { onExchange });
    handlers.onOwnerText("what is running");
    handlers.onTurnComplete("Six processes, nothing heavy.");
    // The durable record is written straight away — it is about what was said.
    expect(invoke).toHaveBeenCalledWith("record_realtime_exchange", {
      userText: "what is running",
      assistantText: "Six processes, nothing heavy.",
    });
    // The exchange waits for her to stop SPEAKING. See the test at the bottom
    // of this file: releasing it at text-end is what made her talk over herself
    // four beats deep every time he opened the app.
    await settled();
    expect(onExchange).toHaveBeenCalledWith("what is running", "Six processes, nothing heavy.");
    expect(invoke).toHaveBeenCalledWith("record_realtime_exchange", {
      userText: "what is running",
      assistantText: "Six processes, nothing heavy.",
    });
  });

  it("records a turn whose words were never transcribed, without inventing his half", () => {
    // Audio-only turns must not vanish from the durable record — and the price
    // of keeping them used to be a line in his transcript reading "(spoken)"
    // that he never said, because the only write available demanded a pair.
    const { handlers, invoke } = wire();
    handlers.onTurnComplete("Nothing needs you.");
    expect(invoke).toHaveBeenCalledWith("record_transcript_line", {
      speaker: "eevee",
      text: "Nothing needs you.",
    });
    expect(invoke.mock.calls.map(([command]) => command))
      .not.toContain("record_realtime_exchange");
  });

  it("writes nothing for an empty turn", () => {
    const { handlers, invoke } = wire();
    handlers.onTurnComplete("");
    expect(invoke).not.toHaveBeenCalled();
  });

  it("runs a tool the model asked for and hands back its result", async () => {
    const { handlers, invoke } = wire(async () => '{"status":"ok"}');
    const output = await handlers.onToolCall("machine__list_processes", { limit: 5 });
    expect(invoke).toHaveBeenCalledWith("realtime_invoke_tool", {
      name: "machine__list_processes",
      arguments: { limit: 5 },
    });
    expect(output).toBe('{"status":"ok"}');
  });

  it("tells the model a tool failed rather than throwing at it", async () => {
    // She has to be able to say she could not find something out. A throw
    // becomes a harness error he never hears in her voice.
    const { handlers } = wire(async () => {
      throw new Error("disk offline");
    });
    const output = await handlers.onToolCall("machine__list_processes", {});
    expect(JSON.parse(output).status).toBe("failed");
    expect(output).toContain("disk offline");
  });

  it("survives a durable-record write that fails", async () => {
    // Losing the log entry must not take the conversation down with it.
    const { handlers } = wire(async (command) => {
      if (command === "record_realtime_exchange") throw new Error("db locked");
      return {};
    });
    expect(() => handlers.onTurnComplete("Build passed.")).not.toThrow();
    await Promise.resolve();
  });

  it("passes errors and closure through to the caller", () => {
    const { handlers, errors, onClosed } = wire();
    handlers.onError("socket died");
    expect(errors).toEqual(["socket died"]);
    handlers.onClose();
    expect(onClosed).toHaveBeenCalled();
  });

  it("forwards microphone level for the HUD", () => {
    const onLevel = vi.fn();
    const { handlers } = wire(undefined, { onLevel });
    handlers.onLevel?.(0.42);
    expect(onLevel).toHaveBeenCalledWith(0.42);
  });
});

describe("the follow-up window", () => {
  it("closes the microphone when he stops talking to her", async () => {
    // His complaint, three days running: "Keeps picking up on things I'm not
    // saying and answering random B.S." The old cascade disarmed itself; the
    // realtime path never did, so once summoned it listened until the app
    // closed and an afternoon of television had an unlimited run at her.
    vi.useFakeTimers();
    try {
      const onIdle = vi.fn();
      const { handlers } = wire(undefined, {}, { onIdle });
      handlers.onTurnComplete("Six processes, nothing heavy.");
      expect(onIdle).not.toHaveBeenCalled();
      // The window is armed when she stops SPEAKING, not when the text stops,
      // so the speech chain has to drain before the clock starts. That is the
      // point: measuring silence from the end of her own sentence is what the
      // window is for.
      await vi.advanceTimersByTimeAsync(0);
      expect(onIdle).not.toHaveBeenCalled();
      await vi.advanceTimersByTimeAsync(FOLLOW_UP_WINDOW_MS + 100);
      expect(onIdle).toHaveBeenCalled();
    } finally {
      vi.useRealTimers();
    }
  });

  it("never closes on him mid-conversation", async () => {
    // The failure direction that matters. A window that shuts while he is
    // thinking is an Eevee who hangs up on him, which is worse than the bug.
    vi.useFakeTimers();
    try {
      const onIdle = vi.fn();
      const { handlers } = wire(undefined, {}, { onIdle });
      handlers.onTurnComplete("Done.");
      vi.advanceTimersByTime(FOLLOW_UP_WINDOW_MS - 1_000);
      handlers.onOwnerStartedSpeaking();
      vi.advanceTimersByTime(FOLLOW_UP_WINDOW_MS - 1_000);
      expect(onIdle).not.toHaveBeenCalled();
    } finally {
      vi.useRealTimers();
    }
  });

  it("gives a real pause room to breathe", () => {
    // Long enough that he can think, type, or look something up without being
    // hung up on; short enough that a room he has left goes quiet.
    expect(FOLLOW_UP_WINDOW_MS).toBeGreaterThanOrEqual(60_000);
    expect(FOLLOW_UP_WINDOW_MS).toBeLessThanOrEqual(180_000);
  });
});

describe("the unanswered ceiling", () => {
  it("closes a microphone that noise has been holding open", async () => {
    // The exact shape found in his own ui.log: a session opened at 1785440127
    // with seven wordless turn hits over the following seven minutes and no
    // disarm line after any of them. Each hit cancelled the follow-up window,
    // so the short clock never once ran out.
    vi.useFakeTimers();
    try {
      const onIdle = vi.fn();
      const { handlers } = wire(undefined, {}, { onIdle });
      handlers.onTurnComplete("Done.");

      // Noise every thirty seconds for the whole ceiling, which under the old
      // rule kept the session open indefinitely.
      for (let elapsed = 0; elapsed < UNANSWERED_CEILING_MS; elapsed += 30_000) {
        handlers.onOwnerStartedSpeaking();
        await handlers.shouldAnswer("", { peak: 0.0004, ambient: 0.0003 });
        vi.advanceTimersByTime(30_000);
      }
      expect(onIdle).toHaveBeenCalled();
    } finally {
      vi.useRealTimers();
    }
  });

  it("is reset only by a turn she actually answered", async () => {
    vi.useFakeTimers();
    try {
      const onIdle = vi.fn();
      const { handlers } = wire(undefined, {}, { onIdle });

      vi.advanceTimersByTime(UNANSWERED_CEILING_MS - 10_000);
      // A real sentence, loud and worded: the one thing the room cannot fake.
      expect(await handlers.shouldAnswer("what broke?", {
        peak: 0.09,
        ambient: 0.0004,
        pcm: "AAAA",
        rate: 24_000,
      })).toBe(true);
      handlers.onTurnComplete("Two tests.");

      // Past the original deadline, and still open because he spoke.
      vi.advanceTimersByTime(20_000);
      expect(onIdle).not.toHaveBeenCalled();
    } finally {
      vi.useRealTimers();
    }
  });

  it("stops counting when the socket closes", () => {
    // A timer outliving its session fires onIdle at whatever is open by then,
    // which on a fast reconnect is the next conversation.
    vi.useFakeTimers();
    try {
      const onIdle = vi.fn();
      const { handlers } = wire(undefined, {}, { onIdle });
      handlers.onClose();
      vi.advanceTimersByTime(UNANSWERED_CEILING_MS * 2);
      expect(onIdle).not.toHaveBeenCalled();
    } finally {
      vi.useRealTimers();
    }
  });

  it("outlasts the follow-up window rather than racing it", () => {
    // If the ceiling were the shorter of the two it would be the one hanging up
    // on him mid-conversation, which is the failure the follow-up window's own
    // test exists to prevent.
    expect(UNANSWERED_CEILING_MS).toBeGreaterThan(FOLLOW_UP_WINDOW_MS);
  });
});

describe("the timers and work in flight", () => {
  it("does not hang up on her while a tool is running", () => {
    // THE bug, from the ledger: he asked for the news at 1785512532, the
    // follow-up window disarmed the session at 1785512624, and the lookup
    // succeeded at 1785512851 — on a session that had already closed. The
    // answer had nowhere to go, so she said "I'll grab the headlines" and then
    // nothing, forever.
    vi.useFakeTimers();
    try {
      const onIdle = vi.fn();
      let release: (value: string) => void = () => {};
      const pending = new Promise<string>((resolve) => {
        release = resolve;
      });
      const { handlers } = wire(
        async (command) => (command === "realtime_invoke_tool" ? pending : ({} as never)),
        {},
        { onIdle },
      );

      handlers.onTurnComplete("I'll grab the headlines.");
      void handlers.onToolCall("current_information__lookup", {});

      // Past the window that used to close her mid-fetch, inside the bound.
      vi.advanceTimersByTime(FOLLOW_UP_WINDOW_MS + 20_000);
      expect(onIdle).not.toHaveBeenCalled();

      release("{}");
    } finally {
      vi.useRealTimers();
    }
  });

  it("closes normally once the tool has returned", async () => {
    // The safety property must survive the fix: a finished tool is finished,
    // and the microphone still has to shut on a room he has left.
    vi.useFakeTimers();
    try {
      const onIdle = vi.fn();
      const { handlers } = wire(async () => "{}" as never, {}, { onIdle });

      await handlers.onToolCall("current_information__lookup", {});
      vi.advanceTimersByTime(FOLLOW_UP_WINDOW_MS + 1_000);
      expect(onIdle).toHaveBeenCalled();
    } finally {
      vi.useRealTimers();
    }
  });

  it("gives up on a tool that never returns", () => {
    // Without a bound, a hung tool pins the microphone open forever — which is
    // precisely what the ceiling was built to prevent. Deferring to work must
    // not become a licence to wait indefinitely.
    vi.useFakeTimers();
    try {
      const onIdle = vi.fn();
      const { handlers } = wire(
        async (command) =>
          command === "realtime_invoke_tool"
            ? (new Promise(() => {}) as never)
            : ({} as never),
        {},
        { onIdle },
      );

      handlers.onTurnComplete("Working on it.");
      void handlers.onToolCall("current_information__lookup", {});

      // Past the tool patience and then past a full window.
      vi.advanceTimersByTime(FOLLOW_UP_WINDOW_MS * 4);
      expect(onIdle).toHaveBeenCalled();
    } finally {
      vi.useRealTimers();
    }
  });
});

describe("a turn is over when she stops SPEAKING, not when the text stops", () => {
  it("holds the exchange until the speech chain has settled", async () => {
    // The bug he reported: "Eevee keeps talking over herself in like 4-5
    // different instances every time I open the app."
    //
    // The opening is four beats — greeting, overnight rundown, what she took
    // care of, suggestions — released one at a time by the speech queue, which
    // waits for `onExchange` before letting the next one go. `onTurnComplete`
    // fires when the SOCKET finishes sending text, and in this design that is
    // nowhere near the end of her speaking: the text goes to
    // `RealtimeSpeechQueue`, which restyles each phrase and plays it through
    // ElevenLabs. So `onExchange` fired while she was mid-sentence and the next
    // beat went straight into her, four deep.
    let releaseSpeak: (() => void) | undefined;
    const exchanges: string[] = [];
    const phases: RealtimePhase[] = [];
    const speech = new RealtimeSpeechQueue({
      refine: async (phrase) => phrase,
      // A speaker that has NOT finished. This is the whole point: the text is
      // done and the audio is not.
      speak: () =>
        new Promise<void>((resolve) => {
          releaseSpeak = resolve;
        }),
      stop: () => undefined,
    });
    const handlers = buildRealtimeHandlers({
      invoke: (async () => ({})) as never,
      setPhase: (phase) => phases.push(phase),
      setError: () => undefined,
      onClosed: () => undefined,
      ownerText: { current: "what happened overnight" },
      options: {
        invoke: (async () => ({})) as never,
        onExchange: (spoken: string) => exchanges.push(spoken),
      } as never,
      speech,
    });

    handlers.onAssistantDelta?.("Morning, Boss. ");
    handlers.onTurnComplete("Morning, Boss.");
    await Promise.resolve();
    await Promise.resolve();

    expect(exchanges).toEqual([]);
    expect(phases).not.toContain("listening");

    releaseSpeak?.();
    await speech.idle();
    await Promise.resolve();
    await Promise.resolve();

    expect(exchanges).toEqual(["what happened overnight"]);
    expect(phases).toContain("listening");
  });
});

describe("the speaker gate", () => {
  /** A turn that clears the meter and the wording test, with audio banked. */
  const spoken = { peak: 0.05, ambient: 0.0005, pcm: "AAAA", rate: 24_000 };

  it("refuses a turn the voiceprint says was not him", async () => {
    // The whole point, in one test. This transcript is a real, loud, fluent
    // English sentence — it clears every gate that existed before — and it came
    // out of a television.
    const { handlers, invoke } = wire(async (command) =>
      command === "observe_ambient_audio_turn"
        ? {
            judgement: {
              answer: false,
              reason: "not-his-voice",
              status: "refused",
              score: 0.21,
              note: null,
            },
            ambient: {
              decision: { should_respond: false, state: "HUMAN_TO_HUMAN" },
              recorded_locally: true,
              rolling_records: 1,
            },
          }
        : {},
    );
    expect(await handlers.shouldAnswer("so what do you think happens next", spoken)).toBe(false);
    expect(invoke).toHaveBeenCalledWith("js_log", {
      message: expect.stringContaining("not-his-voice"),
    });
  });

  it("answers a turn the voiceprint accepts", async () => {
    const { handlers } = wire(async (command) =>
      command === "observe_ambient_audio_turn"
        ? {
            judgement: { answer: true, reason: "owner", status: "verified", score: 0.88, note: null },
            ambient: {
              decision: { should_respond: true, state: "ADDRESSED" },
              recorded_locally: true,
              rolling_records: 1,
            },
          }
        : {},
    );
    expect(await handlers.shouldAnswer("open the map", spoken)).toBe(true);
  });

  it("keeps verified Connor speech silent when unified addressee state says thinking aloud", async () => {
    const { handlers, invoke } = wire(async (command) =>
      command === "observe_ambient_audio_turn"
        ? {
            judgement: { answer: true, reason: "owner", status: "verified", score: 0.90 },
            ambient: {
              decision: { should_respond: false, state: "THINKING_ALOUD" },
              recorded_locally: true,
              rolling_records: 1,
            },
          }
        : {},
    );
    expect(await handlers.shouldAnswer("Why the hell is this returning null?", spoken))
      .toBe(false);
    expect(invoke).toHaveBeenCalledWith(
      "observe_ambient_audio_turn",
      expect.objectContaining({ selfDirectedMarkers: true }),
    );
  });

  it("binds the realtime emergency confirmation to the backend challenge and never reaches cognition", async () => {
    const prompts = vi.fn();
    const states = vi.fn();
    const emergencyCalls: Record<string, unknown>[] = [];
    const { handlers, invoke } = wire(
      async (command, args) => {
        if (command === "emergency_process_voice_turn") {
          emergencyCalls.push(args ?? {});
          if (emergencyCalls.length === 1) {
            return {
              state: "CONFIRMATION_PENDING",
              confirmation_request: {
                challenge_id: "realtime-emergency-7",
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
          return {
            state: "CONFIRMED",
            confirmation_request: null,
            confirmation_result: "confirmed",
            action_ready: true,
            external_action_performed: false,
            calibration_loaded: true,
            observed_signal_count: 3,
          };
        }
        return {};
      },
      { onEmergencyPrompt: prompts, onEmergencyState: states },
    );

    expect(await handlers.shouldAnswer("Eevee?", spoken)).toBe(false);
    expect(prompts).toHaveBeenCalledWith("Are you sure?", "spoken");
    expect(await handlers.shouldAnswer("yes", spoken)).toBe(false);
    expect(emergencyCalls[1]).toMatchObject({ challengeId: "realtime-emergency-7" });
    expect(states).toHaveBeenCalledTimes(2);
    expect(invoke).not.toHaveBeenCalledWith("observe_ambient_audio_turn", expect.anything());
  });

  it("keeps a pending realtime emergency confirmation out of cognition if its gate fails", async () => {
    const prompts = vi.fn();
    const emergencyCalls: Record<string, unknown>[] = [];
    const { handlers, invoke } = wire(
      async (command, args) => {
        if (command === "emergency_process_voice_turn") {
          emergencyCalls.push(args ?? {});
          if (emergencyCalls.length === 1) {
            return {
              state: "CONFIRMATION_PENDING",
              confirmation_request: {
                challenge_id: "realtime-emergency-private",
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
        }
        if (command === "observe_ambient_audio_turn") {
          return {
            judgement: { answer: true, reason: "owner", status: "verified" },
            ambient: {
              decision: { should_respond: true, state: "ADDRESSED" },
              recorded_locally: true,
              rolling_records: 1,
            },
          };
        }
        return {};
      },
      { onEmergencyPrompt: prompts },
    );

    expect(await handlers.shouldAnswer("Eevee?", spoken)).toBe(false);
    expect(prompts).toHaveBeenCalledWith("Are you sure?", "spoken");
    expect(await handlers.shouldAnswer("yes", spoken)).toBe(false);

    expect(emergencyCalls[1]).toMatchObject({ challengeId: "realtime-emergency-private" });
    expect(invoke).not.toHaveBeenCalledWith(
      "observe_ambient_audio_turn",
      expect.objectContaining({ transcript: "yes" }),
    );
  });

  it("never asks about a turn the local gates already refused", async () => {
    // The round trip is on the path of every answer, so it must not also be on
    // the path of every cough. Silence and wordlessness are decided for free.
    const { handlers, invoke } = wire();
    await handlers.shouldAnswer("我幫你。", { peak: 0.0002, ambient: 0.0005, pcm: "AAAA", rate: 24_000 });
    expect(invoke).not.toHaveBeenCalledWith("observe_ambient_audio_turn", expect.anything());
  });

  it("stays silent when the verifier is dead", async () => {
    const { handlers } = wire(async (command) => {
      if (command === "observe_ambient_audio_turn") throw new Error("sidecar is not running");
      return {};
    });
    expect(await handlers.shouldAnswer("open the map", spoken)).toBe(false);
  });

  it("stays silent when there was no audio to judge", async () => {
    const { handlers, invoke } = wire();
    expect(await handlers.shouldAnswer("stop", { peak: 0.05, ambient: 0.0005 })).toBe(false);
    expect(invoke).not.toHaveBeenCalledWith("observe_ambient_audio_turn", expect.anything());
  });

  it("judges him on his voice and never on his wording", async () => {
    // THE regression, pinned with his own transcript and his own meter. A
    // wording gate shipped here for one hour and refused this exact line at 184
    // times the room, because "going on Eevee" looks like a date to a rule set
    // written to disambiguate a bare-word wake. Nothing about what he says may
    // decide whether he is answered.
    const asked: Record<string, unknown>[] = [];
    const { handlers } = wire(async (command, args) => {
      if (command === "observe_ambient_audio_turn") {
        asked.push(args ?? {});
        return {
          judgement: { answer: true, reason: "owner", status: "verified", score: 0.91, note: null },
          ambient: {
            decision: { should_respond: true, state: "ADDRESSED" },
            recorded_locally: true,
            rolling_records: 1,
          },
        };
      }
      return {};
    });
    for (const line of [
      "What is going on Eevee?",
      "Eevee",
      "I need help with something",
      "so anyway the whole thing fell over",
    ]) {
      expect(await handlers.shouldAnswer(line, { peak: 0.267, ambient: 0.0014, pcm: "AAAA", rate: 24_000 })).toBe(true);
    }
    // Wording may inform addressee state, but it can never assert the audio
    // facts that authorize a response. Rust derives those from this PCM.
    expect(asked.every((call) => typeof call.transcript === "string")).toBe(true);
    expect(asked.every((call) => !("speakerStatus" in call) && !("source" in call))).toBe(true);
  });
});
