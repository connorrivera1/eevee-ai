import { describe, expect, it } from "vitest";
import {
  decideTranscript,
  MAX_BANKED_TURNS,
  MIC_CHUNK_MS,
  REALTIME_SAMPLE_RATE,
  TURN_DETECTION_EAGERNESS,
  credentialIsUsable,
  sessionConfiguration,
  turnTimingLine,
} from "./realtimeVoice";

const TOOLS = [
  {
    name: "machine__list_processes",
    description: "List running processes.",
    parameters: { type: "object", properties: {} },
  },
];

function session(instructions = "You are Eevee.", tools = TOOLS) {
  return sessionConfiguration(instructions, tools).session as Record<string, unknown>;
}

function audioInput() {
  const audio = session().audio as Record<string, Record<string, unknown>>;
  return audio.input;
}

describe("sessionConfiguration", () => {
  it("takes text back, not speech", () => {
    // The hinge of the whole design. Text leaves a sentence in our hands before
    // anything is spoken, which is what lets the LoRA restyle it, the figure
    // guard check it, and ElevenLabs say it in the owner's own voice. Audio
    // output makes all three impossible.
    expect(session().output_modalities).toEqual(["text"]);
    expect(session().audio).not.toHaveProperty("output");
  });

  it("decides he spoke with a model, not a loudness threshold", () => {
    // His report of the energy VAD: "it keeps perceiving me as talking to it so
    // it just keeps answering random shit I'm not saying." An energy gate
    // cannot tell him from a cough; a semantic one asks whether the utterance
    // was addressed to her and actually finished.
    const turnDetection = audioInput().turn_detection as Record<string, unknown>;
    expect(turnDetection.type).toBe("semantic_vad");
    expect(turnDetection.eagerness).toBe("low");
    expect(TURN_DETECTION_EAGERNESS).toBe("low");
  });

  it("still lets him cut her off", () => {
    // The reason for moving to realtime in the first place. Keeping text output
    // must not cost the property that motivated the change.
    const turnDetection = audioInput().turn_detection as Record<string, unknown>;
    expect(turnDetection.interrupt_response).toBe(true);
  });

  it("never lets the model decide on its own that it is time to answer", () => {
    // His log, verbatim:
    //
    //     realtime conversation started
    //     realtime heard:
    //
    // An empty transcript, and a reply to it. With `create_response` true the
    // model answers the moment its endpointer thinks a turn ended — including
    // when the audio held no words. A cough commits a turn, transcribes to
    // nothing, and she answers the nothing.
    //
    // The response is created by us instead, only once a transcript comes back
    // with words in it. Silence produces silence.
    const turnDetection = audioInput().turn_detection as Record<string, unknown>;
    expect(turnDetection.create_response).toBe(false);
  });

  it("transcribes his side, so the log is not one-sided", () => {
    // Text mode does not transcribe the owner unless asked. Without this the
    // conversation record fills with replies to nothing.
    expect(audioInput().transcription).toMatchObject({ model: "gpt-4o-mini-transcribe" });
  });

  it("pins the transcriber to the language he actually speaks", () => {
    // Left to auto-detect, this decoder answered a silent microphone in
    // Mandarin and in Russian on his screen, and Eevee replied to both.
    expect(audioInput().transcription).toMatchObject({ language: "en" });
  });

  it("carries Eevee's tools", () => {
    // Faster models were rejected over exactly this: Eevee without her tools
    // is a chatbot.
    const tools = session().tools as { type: string; name: string }[];
    expect(tools).toHaveLength(1);
    expect(tools[0]).toMatchObject({ type: "function", name: "machine__list_processes" });
  });

  it("carries the register instructions verbatim", () => {
    // The voice now comes from the corpus upstream and from ElevenLabs
    // downstream, so nothing here should be rewriting the instructions.
    expect(session("Address him as Sir or Boss.").instructions)
      .toBe("Address him as Sir or Boss.");
  });

  it("sends microphone audio in small enough chunks to be interrupted on", () => {
    expect(MIC_CHUNK_MS).toBeLessThanOrEqual(20);
    expect(audioInput().format).toMatchObject({ rate: REALTIME_SAMPLE_RATE });
  });

  it("handles a session with no tools at all", () => {
    expect(session("x", []).tools).toEqual([]);
  });
});

describe("decideTranscript", () => {
  const audio = { peak: 0.05, ambient: 0.0005 };
  const yes = () => true;
  const no = () => false;

  it("answers and attributes a turn he actually spoke", async () => {
    expect(await decideTranscript("open the map", audio, "item_1", yes)).toEqual({
      answer: true,
      attribute: true,
      deleteItemId: null,
    });
  });

  it("removes a refused turn from the session instead of leaving it there", async () => {
    // The hole that made the gate look like it was leaking. An ignored turn is
    // still a user message in the model's history, so the television's line sat
    // there and got answered on his next real turn — one turn late, which reads
    // exactly like the gate not working.
    expect(await decideTranscript("is Renee on there?", audio, "item_9", no)).toEqual({
      answer: false,
      attribute: false,
      deleteItemId: "item_9",
    });
  });

  it("never writes a refused turn down as something he said", async () => {
    // onOwnerText feeds the HUD and the durable record. A TikTok must not be
    // quoted back to him tomorrow as his own words.
    expect((await decideTranscript("好。", audio, "item_3", no)).attribute).toBe(false);
  });

  it("copes with a refusal that has no item to delete", async () => {
    expect((await decideTranscript("", audio, "", no)).deleteItemId).toBeNull();
  });
});

describe("banked turn measurements", () => {
  it("keeps a small bound, because the drain is not guaranteed", () => {
    // The queue is fed on every committed turn and emptied only when a
    // transcript comes back. On a socket that stays open for hours — which is
    // now the normal case, since proactive speech needs it open — an unbounded
    // queue is a slow leak, and its head is a measurement far too stale to
    // judge anything by.
    expect(MAX_BANKED_TURNS).toBeGreaterThan(1);
    expect(MAX_BANKED_TURNS).toBeLessThanOrEqual(16);
  });
});

describe("turn timing", () => {
  it("measures from the moment he stopped talking, not from the transcript", () => {
    // The number he complains about starts when he finishes a sentence. Every
    // later zero point would report something smaller than what he experiences
    // — precise, and about the wrong thing.
    const line = turnTimingLine(
      { stoppedAt: 1_000, transcribedAt: 1_400, requestedAt: 1_410, reported: true },
      2_900,
    );
    expect(line).toContain("heardAt=400ms");
    expect(line).toContain("transcribe=400ms");
    expect(line).toContain("firstToken=1900ms");
    expect(line).toContain("model=1490ms");
  });

  it("distinguishes a stage that never happened from one that took no time", () => {
    // "0ms" for a request that was never sent would hide exactly the failure
    // worth finding: the turn that silently never asked for an answer.
    const line = turnTimingLine({ stoppedAt: 1_000, reported: true }, 1_500);
    expect(line).toContain("heardAt=-");
    expect(line).toContain("transcribe=-");
    expect(line).toContain("requested=-");
    expect(line).toContain("model=-");
    // But the one measurement that IS available is still reported.
    expect(line).toContain("firstToken=500ms");
  });

  it("splits the wait into the three suspects", () => {
    // The whole point. His log showed first audio at 1.9s and 3.5s with no
    // breakdown, so the transcriber, the model and the speech vendor were three
    // plausible suspects with no evidence between them.
    const line = turnTimingLine(
      { stoppedAt: 0, transcribedAt: 300, requestedAt: 305, reported: true },
      1_800,
    );
    expect(line).toMatch(/transcribe=\d+ms/);
    expect(line).toMatch(/model=\d+ms/);
  });
});

describe("credentialIsUsable", () => {
  it("refuses a token that has already expired", () => {
    // `expires_at` was minted, serialized across, and read by nothing — while
    // the Rust doc comment promised a reconnect that did not exist. A dead
    // token now fails with a sentence instead of an opaque handshake drop.
    expect(credentialIsUsable({ expires_at: 1_700_000_000 }, 1_700_000_001_000)).toBe(
      false,
    );
  });

  it("accepts one that is still alive", () => {
    expect(credentialIsUsable({ expires_at: 1_700_000_060 }, 1_700_000_000_000)).toBe(
      true,
    );
  });

  it("reads the expiry as seconds, not milliseconds", () => {
    // The units are the whole trap: treated as milliseconds, every credential
    // looks decades expired and she never opens a socket at all.
    expect(credentialIsUsable({ expires_at: 1_700_000_060 }, 1_700_000_059_000)).toBe(
      true,
    );
  });

  it("does not refuse when the mint returned no expiry", () => {
    // A missing field is not evidence of expiry. Let the handshake speak.
    expect(credentialIsUsable({ expires_at: 0 }, 1_700_000_000_000)).toBe(true);
    expect(credentialIsUsable({ expires_at: Number.NaN }, 1_700_000_000_000)).toBe(true);
  });
});
