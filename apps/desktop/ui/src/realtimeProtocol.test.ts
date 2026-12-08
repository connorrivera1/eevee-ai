import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { openRealtimeSession, type RealtimeHandlers } from "./realtimeVoice";

/**
 * The turn, end to end, against a fake socket.
 *
 * # Why this file exists
 *
 * The owner, fairly: "why can't you fix this on your own, it's so annoying
 * having to manually debug everything."
 *
 * He was right. Every voice bug today was found by asking him to open the app,
 * try something, screenshot it and report back — because the protocol handling
 * lives inside `openRealtimeSession`, which constructs its own `WebSocket` and
 * therefore could not be driven from a test. The tool layer had tests; the
 * conversation did not, so the conversation is where the bugs hid.
 *
 * `WebSocket` is a global, and a global can be stubbed. That is the whole seam.
 * With it, a full turn — owner speaks, model calls a tool, tool returns, model
 * answers — runs in milliseconds with no network, no audio, and no owner.
 */

interface Sent {
  type: string;
  [key: string]: unknown;
}

class FakeSocket {
  static OPEN = 1;
  static CONNECTING = 0;
  static instances: FakeSocket[] = [];

  readyState = FakeSocket.OPEN;
  sent: Sent[] = [];
  private listeners = new Map<string, ((event: unknown) => void)[]>();

  constructor(
    public url: string,
    public protocols?: string | string[],
  ) {
    FakeSocket.instances.push(this);
  }

  addEventListener(type: string, handler: (event: unknown) => void) {
    const existing = this.listeners.get(type) ?? [];
    existing.push(handler);
    this.listeners.set(type, existing);
    // The session awaits "open"; deliver it on the next tick so the caller has
    // finished wiring its handlers first.
    if (type === "open") queueMicrotask(() => handler({}));
  }

  removeEventListener() {}

  send(raw: string) {
    this.sent.push(JSON.parse(raw) as Sent);
  }

  close() {
    this.readyState = 3;
  }

  emit(type: string, event: unknown = {}) {
    for (const handler of this.listeners.get(type) ?? []) handler(event);
  }

  /** Push a server message into the session. */
  deliver(message: unknown) {
    for (const handler of this.listeners.get("message") ?? []) {
      handler({ data: JSON.stringify(message) });
    }
  }

  /** Everything sent of one type. */
  ofType(type: string): Sent[] {
    return this.sent.filter((message) => message.type === type);
  }
}

function handlers(overrides: Partial<RealtimeHandlers> = {}): RealtimeHandlers {
  return {
    onAssistantText: () => {},
    onAssistantDelta: () => {},
    onOwnerText: () => {},
    shouldAnswer: () => true,
    onOwnerStartedSpeaking: () => {},
    onTurnComplete: () => {},
    onToolCall: async () => "{}",
    onError: () => {},
    onClose: () => {},
    ...overrides,
  };
}

const CREDENTIAL = { value: "ephemeral-token", model: "gpt-realtime-2.1" };

async function openSession(given: Partial<RealtimeHandlers> = {}) {
  const session = await openRealtimeSession(
    CREDENTIAL as never,
    "instructions",
    [{ name: "current_information__lookup", description: "look things up", parameters: {} }] as never,
    handlers(given),
  );
  const socket = FakeSocket.instances.at(-1)!;
  return { session, socket };
}

beforeEach(() => {
  FakeSocket.instances = [];
  vi.stubGlobal("WebSocket", FakeSocket);
  // The session brings up a microphone; none of these tests are about audio.
  vi.stubGlobal("navigator", {
    mediaDevices: { getUserMedia: async () => ({ getTracks: () => [] }) },
  });
  vi.stubGlobal("AudioContext", class {
    state = "running";
    destination = {};
    audioWorklet = { addModule: async () => {} };
    createMediaStreamSource() {
      return { connect: () => {} };
    }
    createGain() {
      return { gain: { value: 1 }, connect: () => {} };
    }
    resume = async () => {};
    close = async () => {};
  });
  vi.stubGlobal("AudioWorkletNode", class {
    port = {
      addEventListener: () => {},
      start: () => {},
      close: () => {},
    };
    connect() {}
    disconnect() {}
  });
  vi.stubGlobal("URL", { createObjectURL: () => "blob:x", revokeObjectURL: () => {} });
  vi.stubGlobal("Blob", class {});
});

afterEach(() => {
  vi.unstubAllGlobals();
});

describe("a full turn over the wire", () => {
  it("asks the model to answer after a tool returns", async () => {
    // THE bug the owner hit: he asked for the news, the lookup succeeded in the
    // ledger, and she never spoke a word of it. The session runs with
    // `create_response: false`, so nothing answers on its own — if the tool
    // result is submitted without a `response.create` behind it, the turn
    // simply ends in silence and the microphone times out ninety seconds later.
    const { socket } = await openSession({
      onToolCall: async () => JSON.stringify({ status: "ok", output: "headlines" }),
    });

    socket.deliver({
      type: "response.function_call_arguments.done",
      name: "current_information__lookup",
      call_id: "call-1",
      arguments: JSON.stringify({ query: "top news" }),
    });
    // The dispatch is a promise chain; let it settle.
    await new Promise((resolve) => setTimeout(resolve, 0));

    const outputs = socket.sent.filter(
      (message) =>
        message.type === "conversation.item.create"
        && (message.item as { type?: string } | undefined)?.type === "function_call_output",
    );
    expect(outputs).toHaveLength(1);
    expect(socket.ofType("response.create")).toHaveLength(1);
  });

  it("reports the finished answer exactly once", async () => {
    const completed: string[] = [];
    const { socket } = await openSession({
      onTurnComplete: (text) => completed.push(text),
    });

    socket.deliver({ type: "response.output_text.delta", delta: "Three things " });
    socket.deliver({ type: "response.output_text.delta", delta: "happened today." });
    socket.deliver({ type: "response.done" });

    expect(completed).toEqual(["Three things happened today."]);
  });

  it("does not report an empty turn", async () => {
    // A response that produced no text is not an exchange, and recording one
    // puts a blank row in the conversation log.
    const completed: string[] = [];
    const { socket } = await openSession({ onTurnComplete: (text) => completed.push(text) });
    socket.deliver({ type: "response.done" });
    expect(completed).toEqual([]);
  });

  it("survives a tool that throws, and still asks for an answer", async () => {
    // A failing tool must not end the turn in silence — she has to be able to
    // say what went wrong, which means the model still needs to be asked.
    const { socket } = await openSession({
      onToolCall: async () => {
        throw new Error("the pipeline said no");
      },
    });

    socket.deliver({
      type: "response.function_call_arguments.done",
      name: "current_information__lookup",
      call_id: "call-2",
      arguments: "{}",
    });
    await new Promise((resolve) => setTimeout(resolve, 0));

    expect(socket.ofType("response.create")).toHaveLength(1);
    const output = socket.sent.find(
      (message) =>
        (message.item as { type?: string } | undefined)?.type === "function_call_output",
    );
    expect(String((output?.item as { output?: string }).output)).toContain("failed");
  });

  it("tolerates malformed tool arguments instead of dropping the turn", async () => {
    const seen: unknown[] = [];
    const { socket } = await openSession({
      onToolCall: async (_name, args) => {
        seen.push(args);
        return "{}";
      },
    });

    socket.deliver({
      type: "response.function_call_arguments.done",
      name: "current_information__lookup",
      call_id: "call-3",
      arguments: "{not json",
    });
    await new Promise((resolve) => setTimeout(resolve, 0));

    expect(seen).toEqual([{}]);
    expect(socket.ofType("response.create")).toHaveLength(1);
  });

  it("declares the session with the settings the voice path depends on", async () => {
    const { socket } = await openSession();
    const update = socket.ofType("session.update").at(0);
    const session = (update?.session ?? {}) as Record<string, unknown>;
    // `create_response: false` is why a tool result needs an explicit
    // `response.create`; if this ever flips, the test above stops meaning
    // anything and this one says so.
    const detection = session.audio as Record<string, Record<string, unknown>> | undefined;
    const turn = detection?.input?.turn_detection as Record<string, unknown> | undefined;
    expect(turn?.create_response).toBe(false);
    expect(turn?.interrupt_response).toBe(true);
  });
});

describe("microphone acquisition teardown", () => {
  it("stops every track when getUserMedia resolves after the session failed", async () => {
    let resolveStream: ((stream: MediaStream) => void) | undefined;
    const stop = vi.fn();
    vi.stubGlobal("navigator", {
      mediaDevices: {
        getUserMedia: () =>
          new Promise<MediaStream>((resolve) => {
            resolveStream = resolve;
          }),
      },
    });

    const opening = openRealtimeSession(
      CREDENTIAL as never,
      "instructions",
      [],
      handlers(),
    );
    await Promise.resolve();
    const socket = FakeSocket.instances.at(-1)!;
    socket.emit("error");
    await expect(opening).rejects.toThrow("could not reach the realtime voice service");

    resolveStream?.({ getTracks: () => [{ stop }] } as unknown as MediaStream);
    await Promise.resolve();
    await Promise.resolve();

    expect(stop).toHaveBeenCalledTimes(1);
  });
});

describe("responding after a tool, in the order the API actually sends things", () => {
  it("does not ask for a response while one is still active", async () => {
    // A function call arrives *inside* a response: the server sends
    // `response.function_call_arguments.done` and only later `response.done`
    // for the response that requested it. A fast tool therefore returns while
    // that response is still active — and the realtime API rejects a
    // `response.create` in that state with "conversation already has an active
    // response", which this client reports through `onError` and nowhere the
    // owner can see.
    //
    // Symptom: her first line appears ("I'll grab a quick snapshot of the
    // latest headlines"), the tool succeeds in the ledger three seconds later,
    // and she never speaks again.
    const errors: string[] = [];
    const { socket } = await openSession({
      onToolCall: async () => "{}",
      onError: (message) => errors.push(message),
    });

    // The response that carries the tool call has NOT finished yet.
    socket.deliver({ type: "response.created" });
    socket.deliver({
      type: "response.function_call_arguments.done",
      name: "current_information__lookup",
      call_id: "call-9",
      arguments: "{}",
    });
    await new Promise((resolve) => setTimeout(resolve, 0));

    // The output may be submitted immediately — that is always legal.
    const outputs = socket.sent.filter(
      (message) =>
        (message.item as { type?: string } | undefined)?.type === "function_call_output",
    );
    expect(outputs).toHaveLength(1);

    // But asking for a new response must wait for the active one to finish.
    expect(socket.ofType("response.create")).toHaveLength(0);

    // Once it does, the answer is requested exactly once.
    socket.deliver({ type: "response.done" });
    expect(socket.ofType("response.create")).toHaveLength(1);
  });

  it("asks immediately when no response is active", async () => {
    // The other ordering: the response finished before the tool returned, so
    // there is nothing to wait for and waiting would strand the turn.
    const { socket } = await openSession({ onToolCall: async () => "{}" });

    socket.deliver({ type: "response.created" });
    socket.deliver({
      type: "response.function_call_arguments.done",
      name: "current_information__lookup",
      call_id: "call-10",
      arguments: "{}",
    });
    socket.deliver({ type: "response.done" });
    await new Promise((resolve) => setTimeout(resolve, 0));

    expect(socket.ofType("response.create")).toHaveLength(1);
  });

  it("surfaces an API error where it can actually be seen", async () => {
    // `onError` set a state field nobody was watching, so the one message that
    // would have explained a silent turn went nowhere.
    const errors: string[] = [];
    const { socket } = await openSession({ onError: (message) => errors.push(message) });
    socket.deliver({
      type: "error",
      error: { message: "conversation already has an active response" },
    });
    expect(errors).toEqual(["conversation already has an active response"]);
  });
});

describe("pre-roll audio", () => {
  it("goes into the buffer before anything else the session sends", async () => {
    // The ordering is the entire feature. The wake fires on the sound of her
    // name and this socket opens afterwards, so the start of the request was
    // captured by the detector and not by the microphone here. Delivered
    // second, it would hand the transcriber the end of the sentence followed
    // by its beginning — worse than losing the beginning outright.
    const { socket } = await openSession({ takePreroll: () => ({ pcm: "UFJFUk9MTA==", rate: 24_000 }) });

    const appends = socket.sent.filter(
      (message) => message.type === "input_audio_buffer.append",
    );
    expect(appends.length).toBeGreaterThan(0);
    expect(appends[0].audio).toBe("UFJFUk9MTA==");

    // And it is genuinely first on the wire, not merely first among appends:
    // the only thing allowed ahead of it is the session configuration.
    const index = socket.sent.findIndex(
      (message) => message.type === "input_audio_buffer.append",
    );
    expect(socket.sent.slice(0, index).every((m) => m.type === "session.update")).toBe(
      true,
    );
  });

  it("sends nothing when there is no pre-roll to send", async () => {
    // The shortcut and the mic button open the same socket with no wake behind
    // them. An empty append would be a claim that he said something.
    const { socket } = await openSession({ takePreroll: () => null });
    expect(
      socket.sent.some((message) => message.type === "input_audio_buffer.append"),
    ).toBe(false);
  });

  it("does not require a handler at all", async () => {
    // `takePreroll` is optional, and a session built without it must open
    // exactly as before rather than throwing on the missing call.
    const { socket } = await openSession();
    expect(socket.sent.some((message) => message.type === "session.update")).toBe(true);
  });
});

describe("session.update", () => {
  it("always carries session.type, on every update and not just the first", async () => {
    // From his own log, seventeen times in one session:
    //
    //   realtime error: Missing required parameter: 'session.type'.
    //
    // The opening configuration had it; the instructions refresh did not. And
    // the failure is silent in the way that matters — the socket stays up and
    // the conversation continues, so the only symptom is that her instructions
    // stop being refreshed and she slowly stops knowing what time it is or
    // what he is working on.
    const { session, socket } = await openSession();
    session.updateInstructions("fresh instructions");

    const updates = socket.sent.filter((message) => message.type === "session.update");
    expect(updates.length).toBeGreaterThanOrEqual(2);
    for (const update of updates) {
      expect(
        (update.session as { type?: string } | undefined)?.type,
        `a session.update without session.type is rejected outright: ${JSON.stringify(update)}`,
      ).toBe("realtime");
    }
  });

  it("still refreshes instructions without resetting turn detection", async () => {
    // The reason this path sends a partial session in the first place: a full
    // re-send would re-enable create_response and bring back the
    // answering-at-nothing bug he reported three times.
    const { session, socket } = await openSession();
    socket.sent.length = 0;
    session.updateInstructions("fresh instructions");

    const update = socket.sent.find((message) => message.type === "session.update");
    const sent = update?.session as Record<string, unknown>;
    expect(sent.instructions).toBe("fresh instructions");
    expect(sent.audio).toBeUndefined();
    expect(sent.turn_detection).toBeUndefined();
  });
});

describe("pre-roll rate", () => {
  it("refuses to append audio at a rate the buffer was not opened for", async () => {
    // `preroll_rate` travelled from Swift through the Rust event into this
    // object since the day it was written, and nothing read it. The session
    // declares its input as PCM at REALTIME_SAMPLE_RATE and this appends the
    // helper's bytes straight in — so a mismatch hands the transcriber audio at
    // the wrong speed and it returns confident nonsense for the one moment the
    // pre-roll exists to rescue. Dropping it loses the beginning; appending it
    // garbles the beginning, and a garbled beginning gets answered.
    const dropped: string[] = [];
    const { socket } = await openSession({
      takePreroll: () => ({ pcm: "UFJFUk9MTA==", rate: 16_000 }),
      onDiagnostic: (message: string) => dropped.push(message),
    });

    expect(
      socket.sent.some((message) => message.type === "input_audio_buffer.append"),
    ).toBe(false);
    expect(dropped.join(" ")).toContain("16000");
  });
});

describe("an unprompted line while a response is open", () => {
  it("is refused rather than sent as a second response.create", async () => {
    // Two `response.create` against one live response is the socket error
    // "conversation already has an active response". The drain's own guard is
    // `phase === "speaking"`, which is not the same condition: between a tool
    // call returning and her next words, a response is open and the phase is
    // not "speaking".
    const { socket, session } = await openSession({});
    socket.deliver({ type: "response.created" });

    const before = socket.sent.length;
    expect(session.sendText("stand up")).toBe(false);
    expect(socket.sent.length).toBe(before);

    // And it goes through once the response has finished.
    socket.deliver({ type: "response.done" });
    expect(session.sendText("stand up")).toBe(true);
    expect(
      socket.sent.filter((message) => message.type === "response.create").length,
    ).toBeGreaterThan(0);
  });

  it("is refused BEFORE the server has echoed response.created", async () => {
    // The test above cannot catch the bug the owner kept reporting, because it
    // delivers `response.created` first — so the guard is already up and passes
    // trivially. The real window is between OUR request and that echo, a whole
    // round-trip, and it is where every wake collided:
    //
    //     12:00:11  speaking greeting
    //     12:00:15  speaking work-noticed
    //     12:00:17  realtime error: Conversation already has an active response
    const { socket, session } = await openSession({});

    expect(session.sendText("hey boss")).toBe(true);
    expect(socket.ofType("response.create")).toHaveLength(1);

    // No echo has arrived. Nothing has confirmed anything.
    expect(session.sendText("and the news")).toBe(false);
    expect(socket.ofType("response.create")).toHaveLength(1);

    // The echo lands; still exactly one, and still refused.
    socket.deliver({ type: "response.created" });
    expect(session.sendText("and the news")).toBe(false);
    expect(socket.ofType("response.create")).toHaveLength(1);

    // And she is not muted by it.
    socket.deliver({ type: "response.done" });
    expect(session.sendText("and the news")).toBe(true);
    expect(socket.ofType("response.create")).toHaveLength(2);
  });

  it("keeps the latch up on the very error that says the latch should be up", async () => {
    // "Conversation already has an active response in progress" means the OTHER
    // response is still live. Releasing on it hands the next queued line a clear
    // latch and it collides for real — that was the second half of the cascade.
    const { socket, session } = await openSession({});
    expect(session.sendText("hey boss")).toBe(true);

    socket.deliver({
      type: "error",
      error: {
        message:
          "Conversation already has an active response in progress: resp_ABC.",
      },
    });
    expect(session.sendText("and the news")).toBe(false);
    expect(socket.ofType("response.create")).toHaveLength(1);
  });

  it("still releases on every other error, so a failure cannot mute her", async () => {
    // The counterweight. Holding on the conflict error is only safe because
    // every other error still lowers the latch — a failed response that never
    // released it is how she stops speaking altogether.
    const { socket, session } = await openSession({});
    expect(session.sendText("hey boss")).toBe(true);

    socket.deliver({ type: "error", error: { message: "server had a problem" } });
    expect(session.sendText("and the news")).toBe(true);
    expect(socket.ofType("response.create")).toHaveLength(2);
  });
});
