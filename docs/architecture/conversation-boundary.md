# Conversation Boundary

Eevee's Rust runtime owns application truth; the conversational model
owns language. The boundary keeps orchestration, permissions, and state outside
the model while a dedicated local Hermes gateway provides the conversational
engine. ElevenLabs Scribe Realtime v2 and streaming TTS provide the audio
transport around Hermes.

## Authoritative request

`monday-runtime` creates one `ConversationRequest` containing:

- the user's utterance and one typed `ConversationIntent`;
- the configurable `PersonalityDefinition`;
- a bounded `ConversationContext` assembled from runtime, supervision, memory,
  approvals, incidents, projects, and verified accomplishments.

The context contains structured facts, not suggested dialogue. Worker
transcripts and internal reasoning are excluded from conversation history.
Agent completion claims remain unverified until the supervision layer records
task-appropriate evidence.

## Routing

General conversation, questions, brainstorming, teaching, support, and
discussion stay in one persistent Eevee Hermes session. Rust supplies a
bounded `ConversationRequest` context before each turn and records the final
exchange after Hermes completes. The dedicated gateway process exposes live
web research, a validated open-app/open-URL bridge, and read-only computer
inspection. Mutation-capable computer actions and approval requests fail
closed.

Weather, sports, news, prices, schedules, current office-holders, releases, and
similar time-sensitive questions use the dedicated Hermes process's `web`
toolset. Retrieved content is treated as untrusted reference data. The WebView
receives neither a model-provider credential nor an unrestricted Hermes tool
surface.

## Voice and fallbacks

Eevee is the only user-facing identity. Every Hermes session receives the
complete identity and personality contract as a system message. Spoken output
is pinned to ElevenLabs voice `T720RsqorTx4ZZWohrNN` and
`eleven_flash_v2_5`.

Voice activation arms one turn. The client streams mono 16 kHz PCM to
`scribe_v2_realtime` and waits for a substantive immutable
`committed_transcript` before submitting to Hermes. Partial text may cancel
active speech for barge-in, but cannot create a model turn. After Hermes emits
the authoritative `message.complete`, Rust persists the exchange and the
client streams 24 kHz PCM speech. The microphone disarms only after the final
audio buffer drains. Typed turns never enable microphone capture.

Concurrent text and voice activations share one Hermes session, but only
the newest caller receives ownership. That ownership is rechecked after every
awaited context or UI-state operation and once more inside the synchronous send
path. Superseded turns call `session.interrupt`, wait for Hermes to return idle,
cancel queued ElevenLabs audio, and reject stale events before submitting the
new request.

Deterministic text is limited to failure conditions where model wording is not
available: lost connection, unavailable microphone, denied permission,
disconnected Hermes or ElevenLabs transport, authentication failure, and an
unexpected internal error.
